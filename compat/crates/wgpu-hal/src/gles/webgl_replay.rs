// WebGL2 replay is synchronous under the queue's context lock. Remember only
// bindings established by this command buffer, never ambient context state.
use super::{Command as C, MAX_TEXTURE_SLOTS, MAX_VERTEX_ATTRIBUTES};
use glow::HasContext;

#[derive(Debug, PartialEq)]
pub(super) enum Action {
    Emit,
    Skip,
    Boundary,
}

type TextureView = (glow::Texture, u32, crate::FormatAspects, u32, u32);
type Attribute = (glow::Buffer, u32, u32, u32, u32, i32, u32, bool);

#[derive(Default)]
pub(super) struct Bindings {
    textures: [Option<TextureView>; MAX_TEXTURE_SLOTS],
    samplers: [Option<Option<glow::Sampler>>; MAX_TEXTURE_SLOTS],
    uniforms: [Option<(glow::Buffer, i32, i32)>; 32],
    attributes: [Option<Attribute>; MAX_VERTEX_ATTRIBUTES],
    pending_unit: Option<u32>,
    pending_uniform: Option<glow::Buffer>,
    pending_array: Option<glow::Buffer>,
    tracked: bool,
}

impl Bindings {
    // Indexed range binds also select the generic buffer. Texture and attribute
    // setup select a texture unit and ARRAY_BUFFER respectively. Draws only read
    // the indexed state. Restore side effects before any other observer.
    pub(super) unsafe fn finish(&mut self, gl: &glow::Context) {
        if let Some(unit) = self.pending_unit {
            unsafe { gl.active_texture(glow::TEXTURE0 + unit) };
        }
        if let Some(buffer) = self.pending_uniform {
            unsafe { gl.bind_buffer(glow::UNIFORM_BUFFER, Some(buffer)) };
        }
        if let Some(buffer) = self.pending_array {
            unsafe { gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffer)) };
        }
        *self = Self::default();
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
                    self.pending_unit = Some(slot);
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
                self.pending_unit = None;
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
                    self.pending_uniform = Some(buffer);
                    return Action::Skip;
                }
                self.pending_uniform = None;
            }
            C::SetVertexAttribute {
                buffer: Some(buffer),
                ref buffer_desc,
                attribute_desc: ref a,
            } if (a.location as usize) < self.attributes.len() => {
                self.tracked = true;
                let desc = (
                    buffer,
                    buffer_desc.stride,
                    buffer_desc.step as u32,
                    a.offset,
                    a.buffer_index,
                    a.format_desc.element_count,
                    a.format_desc.element_format,
                    matches!(a.format_desc.attrib_kind, super::VertexAttribKind::Integer),
                );
                if self.attributes[a.location as usize].replace(desc) == Some(desc) {
                    self.pending_array = Some(buffer);
                    return Action::Skip;
                }
                self.pending_array = None;
            }
            C::UnsetVertexAttribute(i) if (i as usize) < self.attributes.len() => {
                self.attributes[i as usize] = None;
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
    use crate::gles::{AttributeDesc, VertexBufferDesc};
    use core::num::NonZeroU32;
    use Action::{Boundary, Emit, Skip};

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
        assert_eq!(state.pending_unit, Some(1));
        assert_eq!(state.visit(&texture(2, 1, 1)), Emit);
        assert_eq!(state.pending_unit, None);
        assert_eq!(state.visit(&texture(1, 1, 0)), Emit);
        assert_eq!(state.visit(&texture(2, 1, 1)), Emit);
        assert_eq!(state.visit(&texture(40, 1, 2)), Boundary);
    }

    #[test]
    fn buffer_range_and_vertex_state() {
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
        assert_eq!(state.pending_uniform, Some(buffer));
        assert_eq!(state.visit(&range(256, 32)), Emit);
        assert_eq!(state.pending_uniform, None);
        assert_eq!(state.visit(&range(256, 16)), Emit);
        let attr = |offset| C::SetVertexAttribute {
            buffer: Some(buffer),
            buffer_desc: VertexBufferDesc::default(),
            attribute_desc: AttributeDesc {
                offset,
                ..Default::default()
            },
        };
        assert_eq!(state.visit(&attr(0)), Emit);
        assert_eq!(state.visit(&attr(0)), Skip);
        assert_eq!(state.pending_array, Some(buffer));
        assert_eq!(state.visit(&attr(16)), Emit);
        assert_eq!(state.visit(&C::UnsetVertexAttribute(0)), Emit);
        assert_eq!(state.visit(&attr(16)), Emit);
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
            assert_eq!(state.visit(&draw), Emit);
            assert_eq!(state.visit(&draw), Emit);
            assert_eq!(state.visit(&sampler), Skip);
            assert_eq!(state.visit(&boundary), Boundary);
            assert_eq!(Bindings::default().visit(&sampler), Emit);
        }
    }
}
