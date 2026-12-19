//! 窗口内独立模型的离屏预览：按界面矩形固定宽高比的镜头、渲染层与按住逐帧转动。
//!
//! 模型、姿态与高度表由各游戏提供，这里只负责镜头、渲染目标与渲染层。
use bevy::{
    camera::{CameraProjection, RenderTarget, SubCameraView, visibility::RenderLayers},
    core_pipeline::tonemapping::{DebandDither, Tonemapping},
    math::Vec3A,
    prelude::*,
    render::render_resource::TextureFormat,
};

/// 0 是主场景，1 是水面，预览模型只出现在这一层。
pub const LAYER: usize = 2;

/// 原版的正方形 RenderTexture 按实际界面矩形设置透视宽高比，不按纹理尺寸更新。
#[derive(Clone, Debug)]
pub struct Lens(pub PerspectiveProjection);

impl CameraProjection for Lens {
    fn get_clip_from_view(&self) -> Mat4 {
        self.0.get_clip_from_view()
    }
    fn get_clip_from_view_for_sub(&self, view: &SubCameraView) -> Mat4 {
        self.0.get_clip_from_view_for_sub(view)
    }
    fn update(&mut self, _: f32, _: f32) {}
    fn far(&self) -> f32 {
        self.0.far
    }
    fn get_frustum_corners(&self, near: f32, far: f32) -> [Vec3A; 8] {
        self.0.get_frustum_corners(near, far)
    }
}

/// 预览取景：模型中心、模型朝向镜头的方向、镜头距离、视角、界面宽高比与背景色。
#[derive(Clone, Copy, Debug)]
pub struct Framing {
    pub center: Vec3,
    pub facing: Vec3,
    pub distance: f32,
    pub fov: f32,
    pub aspect: f32,
    pub near: f32,
    pub far: f32,
    pub clear: Color,
}

impl Framing {
    /// 模型绕 Y 轴的转角，让模型面向镜头。
    pub fn yaw(&self) -> f32 {
        (-self.facing.x).atan2(-self.facing.z)
    }
}

/// 离屏预览的根节点、镜头与渲染目标纹理。
pub struct Preview {
    pub root: Entity,
    pub camera: Entity,
    pub target: Handle<Image>,
}

/// 生成预览根节点、离屏镜头与渲染目标。模型由调用方挂到 `root` 下。
pub fn spawn(cmd: &mut Commands, images: &mut Assets<Image>, size: u32, framing: Framing) -> Preview {
    let target = images.add(Image::new_target_texture(size, size, TextureFormat::Rgba8UnormSrgb, None));
    let root = cmd.spawn((Transform::default(), Visibility::Inherited)).id();
    let camera = cmd
        .spawn((
            ChildOf(root),
            Camera3d::default(),
            Camera { order: -1, clear_color: ClearColorConfig::Custom(framing.clear), ..default() },
            RenderTarget::Image(target.clone().into()),
            RenderLayers::layer(LAYER),
            Projection::custom(Lens(PerspectiveProjection {
                fov: framing.fov,
                aspect_ratio: framing.aspect,
                near: framing.near,
                far: framing.far,
                ..default()
            })),
            Transform::from_translation(framing.center + framing.facing * framing.distance).looking_at(framing.center, Vec3::Y),
            Tonemapping::None,
            DebandDither::Disabled,
            Msaa::Off,
        ))
        .id();
    Preview { root, camera, target }
}

/// RenderLayers 不沿父级传播。骨骼挂件和特效网格也只允许在离屏镜头中出现。
pub fn tag_meshes(cmd: &mut Commands, body: Entity) {
    cmd.queue(move |world: &mut World| {
        let mut children = world.query::<&Children>();
        let meshes: Vec<_> = children.query(world).iter_descendants(body).filter(|id| world.get::<Mesh3d>(*id).is_some()).collect();
        for entity in meshes {
            world.entity_mut(entity).insert(RenderLayers::layer(LAYER));
        }
    });
}

/// 按住左右键时逐帧转动，松开后保持。
#[derive(Default)]
pub struct Spin {
    degrees: f32,
    held: i8,
}

impl Spin {
    /// 推进一帧并返回当前转角。OnRender 在按住时逐帧转动，左右键的 Up 回调还会同向转一次。
    pub fn frame(&mut self, pressed: i8) -> f32 {
        let step = if pressed == 0 { self.held } else { pressed };
        self.held = pressed;
        self.degrees = (self.degrees + f32::from(step)) % 360.;
        self.degrees.to_radians()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lens_keeps_the_interface_aspect_ratio() {
        let mut lens = Lens(PerspectiveProjection { aspect_ratio: 285. / 320., ..default() });
        lens.update(513., 513.);
        let m = lens.get_clip_from_view();
        assert!((m.y_axis.y / m.x_axis.x - 285. / 320.).abs() < 1e-6);
    }

    #[test]
    fn rotation_per_render_and_release() {
        let mut spin = Spin::default();
        for (pressed, expected) in [(1, 1.), (1, 2.), (0, 3.), (0, 3.), (-1, 2.), (0, 1.), (0, 1.)] {
            assert!((spin.frame(pressed).to_degrees() - expected).abs() < 1e-5);
        }
    }
}
