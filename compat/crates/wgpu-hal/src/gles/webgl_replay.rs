// WebGL2 replay is synchronous under the queue's context lock. Remember only
// bindings established by this command buffer, never ambient context state.
use super::{queue::VertexOps, Command as C, MAX_TEXTURE_SLOTS, MAX_VERTEX_ATTRIBUTES};
use alloc::vec::Vec;
use glow::HasContext;

// 小通道按需分配。长命令列表按页追加，避免在 Wasm 里反复搬运已录好的大块命令。
#[derive(Default)]
pub(super) struct Commands {
    full: Vec<Vec<C>>,
    tail: Vec<C>,
    spare: Vec<Vec<C>>,
}

impl Commands {
    const PAGE: usize = 256;
    const MAX_SPARES: usize = (1536 * 1024) / (Self::PAGE * size_of::<C>());

    #[inline]
    pub(super) fn push(&mut self, cmd: C) {
        if self.tail.len() == self.tail.capacity() && self.tail.len() >= 16 {
            self.next_page();
        }
        self.tail.push(cmd);
    }

    #[cold]
    fn next_page(&mut self) {
        let page = self
            .spare
            .pop()
            .unwrap_or_else(|| Vec::with_capacity(Self::PAGE));
        self.full.push(core::mem::replace(&mut self.tail, page));
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = &C> {
        self.full.iter().flatten().chain(&self.tail)
    }

    pub(super) fn clear(&mut self) {
        self.full.clear();
        self.tail.clear();
    }

    // 编码器只保留尚未使用的空页，在途命令始终独占其所在的页。
    pub(super) fn leave_spares(&mut self, encoder: &mut Self) {
        encoder.spare = core::mem::take(&mut self.spare);
    }

    pub(super) fn recycle(&mut self, buffers: impl Iterator<Item = Self>) {
        // 仅复用这次实际用到的页。下一次提交变小时自动释放多余空间。
        self.spare.clear();
        for buffer in buffers {
            for mut page in buffer.full.into_iter().chain([buffer.tail]) {
                if self.spare.len() < Self::MAX_SPARES && page.capacity() == Self::PAGE {
                    page.clear();
                    self.spare.push(page);
                }
            }
        }
    }
}

#[derive(Debug, PartialEq)]
pub(super) enum Action {
    Emit,
    Skip,
    Boundary,
    Vertex(VertexOps),
    DisableThenDraw(u32),
}

type TextureView = (glow::Texture, u32, crate::FormatAspects, u32, u32);
// WebGL2 pointers capture the bound ARRAY_BUFFER. The divisor and enabled
// state live independently at the same VAO location.
type Pointer = (glow::Buffer, u32, u32, u32, i32, u32, bool);

const _: () = assert!(MAX_VERTEX_ATTRIBUTES <= u32::BITS as usize);

pub(super) unsafe fn disable(gl: &glow::Context, mut mask: u32) {
    while mask != 0 {
        unsafe { gl.disable_vertex_attrib_array(mask.trailing_zeros()) };
        mask &= mask - 1;
    }
}

#[derive(Default, Copy, Clone)]
struct Pending {
    unit: Option<u32>,
    uniform: Option<glow::Buffer>,
    array: Option<glow::Buffer>,
    disables: u32,
}

#[derive(Default)]
pub(super) struct Bindings {
    textures: [Option<TextureView>; MAX_TEXTURE_SLOTS],
    samplers: [Option<Option<glow::Sampler>>; MAX_TEXTURE_SLOTS],
    uniforms: [Option<(glow::Buffer, i32, i32)>; 32],
    attributes: [Option<(Pointer, u32)>; MAX_VERTEX_ATTRIBUTES],
    enabled: u32,
    array: Option<glow::Buffer>,
    pending: Pending,
    tracked: bool,
}

impl Bindings {
    // Indexed range binds also select the generic buffer. Texture and attribute
    // setup select a texture unit and ARRAY_BUFFER respectively. Draws only read
    // the indexed state. Restore side effects before any other observer.
    fn reset(&mut self) -> Pending {
        let pending = self.pending;
        *self = Self::default();
        pending
    }

    pub(super) unsafe fn finish(&mut self, gl: &glow::Context) {
        let pending = self.reset();
        unsafe { disable(gl, pending.disables) };
        if let Some(unit) = pending.unit {
            unsafe { gl.active_texture(glow::TEXTURE0 + unit) };
        }
        if let Some(buffer) = pending.uniform {
            unsafe { gl.bind_buffer(glow::UNIFORM_BUFFER, Some(buffer)) };
        }
        if let Some(buffer) = pending.array {
            unsafe { gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffer)) };
        }
    }

    pub(super) fn visit(&mut self, command: &C) -> Action {
        match *command {
            C::BindTexture {
                slot,
                texture,
                target,
                aspects,
                ref mip_levels,
            } if (slot as usize) < self.textures.len() => {
                self.tracked = true;
                let view = (texture, target, aspects, mip_levels.start, mip_levels.end);
                if self.textures[slot as usize] == Some(view) {
                    self.pending.unit = Some(slot);
                    return Action::Skip;
                }
                // The mip range belongs to the texture, not the unit. Forget
                // all aliases of a different view before it is overwritten.
                for old in &mut self.textures {
                    if old.is_some_and(|v| v.0 == texture && v != view) {
                        *old = None;
                    }
                }
                self.textures[slot as usize] = Some(view);
                self.pending.unit = None;
            }
            C::BindSampler(slot, sampler) if (slot as usize) < self.samplers.len() => {
                self.tracked = true;
                if self.samplers[slot as usize].replace(sampler) == Some(sampler) {
                    return Action::Skip;
                }
            }
            C::BindBuffer {
                target: glow::UNIFORM_BUFFER,
                slot,
                buffer,
                offset,
                size,
            } if (slot as usize) < self.uniforms.len() => {
                self.tracked = true;
                let range = (buffer, offset, size);
                if self.uniforms[slot as usize].replace(range) == Some(range) {
                    self.pending.uniform = Some(buffer);
                    return Action::Skip;
                }
                self.pending.uniform = None;
            }
            C::SetVertexAttribute {
                buffer: Some(buffer),
                ref buffer_desc,
                attribute_desc: ref a,
            } if (a.location as usize) < self.attributes.len() => {
                self.tracked = true;
                // The encoder has folded the binding offset and emulated
                // first-instance offset into a.offset. Compare the full u32.
                let pointer = (
                    buffer,
                    buffer_desc.stride,
                    a.offset,
                    a.buffer_index,
                    a.format_desc.element_count,
                    a.format_desc.element_format,
                    matches!(a.format_desc.attrib_kind, super::VertexAttribKind::Integer),
                );
                let divisor = buffer_desc.step as u32;
                let slot = a.location as usize;
                let old = self.attributes[slot].replace((pointer, divisor));
                let bit = 1 << slot;
                let mut ops = VertexOps::empty();
                if self.enabled & bit == 0 {
                    ops |= VertexOps::ENABLE;
                }
                self.enabled |= bit;
                self.pending.disables &= !bit;

                if old.is_none_or(|(_, step)| step != divisor) {
                    ops |= VertexOps::DIVISOR;
                }
                if old.is_none_or(|(p, _)| p != pointer) {
                    ops |= VertexOps::POINTER;
                    if self.array.replace(buffer) != Some(buffer) {
                        ops |= VertexOps::BIND;
                    }
                }
                // A pointer hit may still select a different generic buffer.
                // Only an emitted bind changes the actual GL selection.
                self.pending.array = (self.array != Some(buffer)).then_some(buffer);
                return if ops.is_empty() {
                    Action::Skip
                } else {
                    Action::Vertex(ops)
                };
            }
            C::UnsetVertexAttribute(i) if (i as usize) < self.attributes.len() => {
                // Changing pipelines unsets all previous locations. A new
                // declaration before any observer cancels the disable.
                if self.attributes[i as usize].is_some() {
                    self.pending.disables |= self.enabled & (1 << i);
                    return Action::Skip;
                }
            }
            C::Draw { .. } | C::DrawIndexed { .. } if self.pending.disables != 0 => {
                let mask = core::mem::take(&mut self.pending.disables);
                self.enabled &= !mask;
                return Action::DisableThenDraw(mask);
            }
            C::Draw { .. }
            | C::DrawIndexed { .. }
            | C::SetIndexBuffer(_)
            | C::SetProgram(_)
            | C::SetPrimitive(_)
            | C::SetViewport { .. }
            | C::SetScissor(_)
            | C::SetStencilFunc { .. }
            | C::SetStencilOps { .. }
            | C::SetDepth(_)
            | C::SetDepthBias(_)
            | C::ConfigureDepthStencil(_)
            | C::SetAlphaToCoverage(_)
            | C::SetBlendConstant(_)
            | C::SetColorTarget { .. }
            | C::SetImmediates { .. }
            | C::SetClipDistances { .. } => {}
            // All pass boundaries, barriers, copies, clears, dispatches and
            // unrecognized commands are conservative invalidation points.
            _ if self.tracked => return Action::Boundary,
            _ => {}
        }
        Action::Emit
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn command_pages_keep_order_and_only_reuse_released_buffers() {
        let mut encoder = Commands::default();
        let n = 16 + 2 * Commands::PAGE + 1;
        for i in 0..n {
            encoder.push(C::ClearDepth(i as f32));
        }
        let mut ready = core::mem::take(&mut encoder);
        ready.leave_spares(&mut encoder);
        assert_eq!(ready.full.len(), 3);
        assert_eq!(ready.iter().count(), n);
        for (i, cmd) in ready.iter().enumerate() {
            assert!(matches!(cmd, C::ClearDepth(v) if *v == i as f32));
        }
        let last = ready.tail.as_ptr();
        encoder.push(C::ClearDepth(-1.0));
        assert_ne!(encoder.tail.as_ptr(), last);
        let tiny = core::mem::take(&mut encoder);
        encoder.recycle([tiny, ready].into_iter());
        assert_eq!(encoder.spare.len(), 3);
        assert!(encoder.spare.iter().all(Vec::is_empty));
        for _ in 0..17 {
            encoder.push(C::ClearDepth(0.0));
        }
        assert_eq!(encoder.tail.as_ptr(), last);
        let mut second = core::mem::take(&mut encoder);
        second.leave_spares(&mut encoder);
        assert_eq!(encoder.spare.len(), 2);
        assert!(second.spare.is_empty());
        second.clear();
        assert!(second.iter().next().is_none());
        encoder.recycle(core::iter::empty());
        assert!(encoder.spare.is_empty());
    }

    #[test]
    fn command_pages_bound_idle_storage_without_limiting_draws() {
        let mut encoder = Commands::default();
        let n = (Commands::MAX_SPARES + 3) * Commands::PAGE;
        for _ in 0..n {
            encoder.push(C::ClearDepth(0.75));
        }
        assert_eq!(encoder.iter().count(), n);
        let ready = core::mem::take(&mut encoder);
        encoder.recycle(core::iter::once(ready));
        assert_eq!(encoder.spare.len(), Commands::MAX_SPARES);
    }
    use crate::gles::{conv, AttributeDesc, Buffer, BufferMapState, MaybeMutex, VertexBufferDesc};
    use alloc::sync::Arc;
    use core::num::NonZeroU32;
    use Action::{Boundary, DisableThenDraw, Emit, Skip, Vertex};
    use VertexOps as V;

    fn texture(slot: u32, id: u32, base: u32) -> C {
        C::BindTexture {
            slot,
            texture: glow::NativeTexture(NonZeroU32::new(id).unwrap()),
            target: glow::TEXTURE_2D,
            aspects: crate::FormatAspects::COLOR,
            mip_levels: base..4,
        }
    }

    #[test]
    fn mip_aliases_and_active_unit() {
        let mut state = Bindings::default();
        assert_eq!(state.visit(&texture(1, 1, 0)), Emit);
        assert_eq!(state.visit(&texture(2, 2, 0)), Emit);
        assert_eq!(state.visit(&texture(1, 1, 0)), Skip);
        assert_eq!(state.pending.unit, Some(1));
        assert_eq!(state.visit(&texture(2, 1, 1)), Emit);
        assert_eq!(state.pending.unit, None);
        assert_eq!(state.visit(&texture(1, 1, 0)), Emit);
        assert_eq!(state.visit(&texture(2, 1, 1)), Emit);
        assert_eq!(state.visit(&texture(40, 1, 2)), Boundary);
    }

    #[test]
    fn uniform_ranges() {
        let mut state = Bindings::default();
        let buffer = glow::NativeBuffer(NonZeroU32::new(1).unwrap());
        let range = |offset, size| C::BindBuffer {
            target: glow::UNIFORM_BUFFER,
            slot: 1,
            buffer,
            offset,
            size,
        };
        assert_eq!(state.visit(&range(0, 32)), Emit);
        assert_eq!(state.visit(&range(0, 32)), Skip);
        assert_eq!(state.pending.uniform, Some(buffer));
        assert_eq!(state.visit(&range(256, 32)), Emit);
        assert_eq!(state.pending.uniform, None);
        assert_eq!(state.visit(&range(256, 16)), Emit);
    }

    fn buffer(id: u32) -> glow::Buffer {
        glow::NativeBuffer(NonZeroU32::new(id).unwrap())
    }

    fn attr(id: u32, location: u32, offset: u32) -> C {
        C::SetVertexAttribute {
            buffer: Some(buffer(id)),
            buffer_desc: VertexBufferDesc {
                stride: 32,
                step: wgt::VertexStepMode::Vertex,
            },
            attribute_desc: AttributeDesc {
                location,
                offset,
                buffer_index: 0,
                format_desc: conv::describe_vertex_format(wgt::VertexFormat::Float32x2),
            },
        }
    }

    #[test]
    fn interleaved_attributes_and_generic_array_binding() {
        let mut state = Bindings::default();
        assert_eq!(state.visit(&attr(1, 0, 0)), Vertex(V::all()));
        assert_eq!(state.visit(&attr(1, 1, 8)), Vertex(V::all() - V::BIND));
        assert_eq!(state.visit(&attr(1, 0, 32)), Vertex(V::POINTER));
        assert_eq!(state.visit(&attr(1, 1, 40)), Vertex(V::POINTER));
        assert_eq!(state.visit(&attr(2, 1, 40)), Vertex(V::BIND | V::POINTER));
        assert_eq!(state.visit(&attr(1, 0, 32)), Skip);
        assert_eq!(state.pending.array, Some(buffer(1)));
        // The skipped command did not actually bind 1. A new pointer
        // into 2 must not rebind, but a new pointer into 1 must.
        assert_eq!(state.visit(&attr(2, 1, 72)), Vertex(V::POINTER));
        assert_eq!(state.pending.array, None);
        assert_eq!(state.visit(&attr(1, 0, 32)), Skip);
        assert_eq!(state.visit(&attr(1, 0, 64)), Vertex(V::BIND | V::POINTER));
        assert_eq!(state.pending.array, None);
    }

    #[test]
    fn independent_format_offset_stride_and_instance_changes() {
        use wgt::VertexFormat::{Uint8x2, Uint8x4, Unorm8x4};
        use wgt::VertexStepMode::{Instance, Vertex as PerVertex};
        let mut state = Bindings::default();
        let mut set = |format, stride, step, offset, buffer_index| {
            state.visit(&C::SetVertexAttribute {
                buffer: Some(buffer(1)),
                buffer_desc: VertexBufferDesc { stride, step },
                attribute_desc: AttributeDesc {
                    location: 3,
                    offset,
                    buffer_index,
                    format_desc: conv::describe_vertex_format(format),
                },
            })
        };
        assert_eq!(set(Unorm8x4, 16, PerVertex, 0, 0), Vertex(V::all()));
        assert_eq!(set(Uint8x4, 16, PerVertex, 0, 0), Vertex(V::POINTER));
        assert_eq!(set(Uint8x2, 16, PerVertex, 0, 0), Vertex(V::POINTER));
        assert_eq!(
            set(wgt::VertexFormat::Sint8x2, 16, PerVertex, 0, 0),
            Vertex(V::POINTER)
        );
        assert_eq!(
            set(Uint8x2, 16, Instance, 0, 0),
            Vertex(V::POINTER | V::DIVISOR)
        );
        assert_eq!(set(Uint8x2, 16, Instance, 16 * 7, 0), Vertex(V::POINTER));
        assert_eq!(set(Uint8x2, 16, Instance, 16 * 7, 0), Skip);
        assert_eq!(set(Uint8x2, 16, PerVertex, 16 * 7, 0), Vertex(V::DIVISOR));
        assert_eq!(
            set(Uint8x2, 16, PerVertex, 0x100_0070, 0),
            Vertex(V::POINTER)
        );
        assert_eq!(
            set(Uint8x2, 32, PerVertex, 0x100_0070, 0),
            Vertex(V::POINTER)
        );
        assert_eq!(
            set(Uint8x2, 32, PerVertex, 0x100_0070, 1),
            Vertex(V::POINTER)
        );
    }

    #[test]
    fn pipeline_reuses_only_locations_redeclared_before_the_draw() {
        let draw = C::DrawIndexed {
            topology: glow::TRIANGLES,
            index_type: glow::UNSIGNED_SHORT,
            index_count: 3,
            index_offset: 0,
            base_vertex: 0,
            first_instance: 0,
            instance_count: 1,
            first_instance_location: None,
        };
        let mut state = Bindings::default();
        assert_eq!(state.visit(&C::UnsetVertexAttribute(0)), Emit);
        for slot in [0, 3, 15] {
            state.visit(&attr(1, slot, 0));
            assert_eq!(state.visit(&C::UnsetVertexAttribute(slot)), Skip);
        }
        assert_eq!(state.visit(&C::SetIndexBuffer(buffer(3))), Emit);
        assert_eq!(state.visit(&attr(1, 3, 0)), Skip);
        assert_eq!(state.visit(&draw), DisableThenDraw(1 | (1 << 15)));
        assert_eq!(state.visit(&draw), Emit);
        assert_eq!(state.visit(&attr(1, 0, 0)), Vertex(V::ENABLE));
        assert_eq!(state.visit(&attr(1, 15, 4)), Vertex(V::ENABLE | V::POINTER));
        assert_eq!(state.visit(&C::UnsetVertexAttribute(3)), Skip);
        assert_eq!(state.visit(&attr(1, 3, 8)), Vertex(V::POINTER));
        assert_eq!(state.visit(&draw), Emit);
    }

    #[test]
    fn writes_and_pass_boundaries_flush_then_forget_the_vao() {
        let dst = Buffer {
            raw: Some(buffer(1)),
            target: glow::ARRAY_BUFFER,
            size: 1024,
            map_flags: 0,
            map_state: Arc::new(MaybeMutex::new(BufferMapState {
                mapped: false,
                data: None,
                offset_of_current_mapping: 0,
            })),
            drop_guard: None,
        };
        for boundary in [
            C::ClearBuffer {
                dst,
                dst_target: glow::ARRAY_BUFFER,
                range: 0..64,
            },
            C::BufferBarrier(buffer(1), wgt::BufferUses::VERTEX),
            C::ResetFramebuffer { is_default: false },
            C::SetVertexAttribute {
                buffer: None,
                buffer_desc: VertexBufferDesc::default(),
                attribute_desc: AttributeDesc::default(),
            },
            attr(1, MAX_VERTEX_ATTRIBUTES as u32, 0),
        ] {
            let mut state = Bindings::default();
            state.visit(&attr(1, 0, 0));
            state.visit(&attr(2, 1, 0));
            assert_eq!(state.visit(&attr(1, 0, 0)), Skip);
            assert_eq!(state.visit(&C::UnsetVertexAttribute(1)), Skip);
            assert_eq!(state.visit(&boundary), Boundary);
            let pending = state.reset();
            assert_eq!(pending.array, Some(buffer(1)));
            assert_eq!(pending.disables, 1 << 1);
            assert_eq!(state.visit(&attr(1, 0, 0)), Vertex(V::all()));
            assert_eq!(state.visit(&attr(2, 1, 0)), Vertex(V::all()));
        }
    }

    #[test]
    fn always_emit_draws_and_break_at_boundaries() {
        for boundary in [
            C::ClearDepth(1.0),
            C::Dispatch([1; 3]),
            C::ResetFramebuffer { is_default: true },
            C::TextureBarrier(wgt::TextureUses::empty()),
        ] {
            let mut state = Bindings::default();
            let sampler = C::BindSampler(0, None);
            let draw = C::Draw {
                topology: glow::TRIANGLES,
                first_vertex: 0,
                vertex_count: 3,
                first_instance: 0,
                instance_count: 1,
                first_instance_location: None,
            };
            assert_eq!(state.visit(&sampler), Emit);
            assert_eq!(state.visit(&attr(1, 0, 0)), Vertex(V::all()));
            assert_eq!(state.visit(&C::UnsetVertexAttribute(0)), Skip);
            assert_eq!(state.visit(&draw), DisableThenDraw(1));
            assert_eq!(state.visit(&draw), Emit);
            assert_eq!(state.visit(&draw), Emit);
            assert_eq!(state.visit(&sampler), Skip);
            assert_eq!(state.visit(&boundary), Boundary);
            assert_eq!(Bindings::default().visit(&sampler), Emit);
        }
    }
}
