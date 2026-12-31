//! 水体与平面倒影：水面材质、河床高度图、倒影相机、可见性剔除与涉水涟漪。
//!
//! 贴图目录、区域、河床来源和贴图加载通道由游戏侧适配，引擎不读任何游戏的资源目录，
//! 也不认识游戏的地图、角色或画质类型。装配与每帧同步都是普通函数，游戏侧用自己的系统包一层。
use bevy_mmo_environment::environment::EnvironmentView;
use bevy::{
    asset::RenderAssetUsages,
    ecs::query::QueryFilter,
    camera::{CameraProjection, Hdr, RenderTarget, primitives::Frustum, visibility::RenderLayers},
    core_pipeline::tonemapping::{DebandDither, Tonemapping},
    light::Skybox,
    math::reflection_matrix,
    mesh::MeshVertexBufferLayoutRef,
    pbr::{MaterialPipeline, MaterialPipelineKey, ScreenSpaceTransmission},
    prelude::*,
    render::{
        render_resource::{AsBindGroup, Extent3d, RenderPipelineDescriptor, SpecializedMeshPipelineError, TextureDimension, TextureFormat},
        storage::ShaderBuffer,
    },
    shader::ShaderRef,
};
// 帧号回读只在支持存储缓冲的后端存在。
#[cfg(not(feature = "webgl-web"))]
use bevy::render::{gpu_readback::{Readback, ReadbackComplete}, render_resource::BufferUsages};
use std::collections::HashMap;

const WATER_LAYER: usize = 1;

// 水系参数属于场景要素，定义在 river 模块；这里转出同名类型，调用处不用改。
pub use bevy_mmo_terrain::river::River;

#[derive(Asset, TypePath, AsBindGroup, Clone, Debug)]
#[bind_group_data(WaterKey)]
pub struct Water {
    #[texture(0)]
    #[sampler(1)]
    diffuse: Handle<Image>,
    #[texture(2)]
    normal: Handle<Image>,
    #[texture(3)]
    foam: Handle<Image>,
    #[texture(4)]
    reflection: Handle<Image>,
    #[texture(5)]
    #[sampler(6)]
    bed: Handle<Image>,
    #[uniform(7)]
    params: [Vec4; 11],
    #[uniform(8)]
    ripples: [Vec4; 6],
    #[uniform(9)]
    bed_domain: Vec4,
    // 帧号计数用存储缓冲回读。WebGL2 没有存储缓冲，这两段绑定在网页的 WebGL2 构建里不存在。
    #[cfg(not(feature = "webgl-web"))]
    #[storage(10, visibility(fragment))]
    samples: Handle<ShaderBuffer>,
    #[cfg(not(feature = "webgl-web"))]
    #[uniform(11)]
    slot: u32,
    key: WaterKey,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WaterKey {
    scene_layout: bool,
    height_field: bool,
}

impl From<&Water> for WaterKey {
    fn from(water: &Water) -> Self {
        water.key
    }
}

// 地形高度已包含场景纵向偏移。保留每个 f32 的位，不把负河床裁成海平面。
// 沿用普通可过滤纹理绑定，着色器只用 textureLoad 逐点取值。
fn bed_heights(heights: &[f32], [nx, nz]: [usize; 2]) -> Image {
    assert_eq!(heights.len(), nx * nz);
    let mut pixels = Vec::with_capacity(4 * heights.len());
    for z in 0..nz {
        for x in 0..nx {
            pixels.extend_from_slice(&heights[x * nz + z].to_le_bytes());
        }
    }
    Image::new(Extent3d {width: nx as u32, height: nz as u32, ..default()}, TextureDimension::D2,
        pixels, TextureFormat::Rgba8Unorm, RenderAssetUsages::RENDER_WORLD)
}

impl Material for Water {
    fn vertex_shader() -> ShaderRef {
        crate::shaders::paths().water.into()
    }
    fn fragment_shader() -> ShaderRef {
        crate::shaders::paths().water.into()
    }
    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Blend
    }
    fn reads_view_transmission_texture(&self) -> bool {
        true
    }
    fn enable_shadows() -> bool {
        false
    }
    fn enable_prepass() -> bool {
        false
    }
    fn specialize(
        _: &MaterialPipeline,
        desc: &mut RenderPipelineDescriptor,
        _: &MeshVertexBufferLayoutRef,
        key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        desc.primitive.cull_mode = None;
        if let Some(fragment) = desc.fragment.as_mut() {
            if key.bind_group_data.scene_layout {
                fragment.shader_defs.push("WATER_SCENE_LAYOUT".into());
            }
            if key.bind_group_data.height_field {
                fragment.shader_defs.push("BED_HEIGHT_FIELD".into());
            }
            // 存储缓冲只在支持它的后端存在，着色器按这个定义决定是否声明绑定并回写帧号。
            #[cfg(not(feature = "webgl-web"))]
            fragment.shader_defs.push("WATER_SAMPLES".into());
        }
        Ok(())
    }
}

// 水面可能包含带坡度的水渠，不能只取 Y 坐标。
#[derive(Component)]
pub struct Mirror {
    surface: Entity,
    surface_pose: Mat4,
    pose_changed: bool,
    local_triangles: Option<Vec<[Vec3; 3]>>,
    plane: Vec4,
    curved: bool,
    triangles: Vec<[Vec3; 3]>,
    wave: f32,
    size: UVec2,
    water: Handle<Water>,
    slot: usize,
    in_view: bool,
    view_start: u32,
}

// 共用一次异步回读。每处水面分别记录最近被遮挡和最近露出的帧号。
#[derive(Component, Default)]
pub struct WaterSamples(Vec<u32>);

impl WaterSamples {
    fn hidden(&self, slot: usize, start: u32, now: u32) -> bool {
        let Some(&[covered, exposed]) = self.0.get(slot..slot + 2) else { return false };
        // 相机变动立即刷新，丢失或迟到的反馈不会让倒影消失。叶隙有任何像素露出就继续绘制。
        covered > start.saturating_add(8) && now.saturating_sub(covered) <= 6
            && covered.saturating_sub(exposed) > 16 && exposed < start
    }
}

/// 视线遮挡用的地形高度场：行主序为 x * grid[1] + y，世界坐标 z 取反。
#[derive(Clone, Copy)]
pub struct HeightField<'a> {
    pub heights: &'a [f32],
    pub grid: [usize; 2],
    pub min: Vec2,
    pub step: Vec2,
}

// 只有视线截面包围盒最高点低于所有覆盖网格的顶点时才剔除，保留波峰和窄缝。
fn terrain_blocks(eye: Vec3, triangle: [Vec3; 3], wave: f32, field: &HeightField, refine: bool) -> bool {
    let [a, b, c] = triangle;
    let min = a.min(b).min(c) - Vec3::splat(wave);
    let max = a.max(b).max(c) + Vec3::splat(wave);
    let distance = eye.xz().distance(eye.xz().clamp(min.xz(), max.xz()));
    if distance < 3. {
        return false;
    }
    let mut depth = 1.5;
    while depth < distance {
        let t = depth / distance;
        let lo = eye.lerp(min, t);
        let hi = eye.lerp(max, t);
        let start = (Vec2::new(lo.x, -hi.z) - field.min) / field.step;
        let end = (Vec2::new(hi.x, -lo.z) - field.min) / field.step;
        if start.min_element() >= 0. && end.x < (field.grid[0] - 1) as f32 && end.y < (field.grid[1] - 1) as f32 {
            let x = start.x as usize..=end.x.ceil() as usize;
            let z = start.y as usize..=end.y.ceil() as usize;
            if x.into_iter().all(|i| z.clone().all(|j| field.heights[i * field.grid[1] + j] > hi.y + 0.08)) {
                return true;
            }
        }
        // 远处的山脊可能恰好落在两个截面间。只对前两轮未能判定的子块加密。
        depth += field.step.max_element().max(depth * if refine { 0.06 } else { 0.12 });
    }
    false
}

fn plane_of(triangles: &[[Vec3; 3]]) -> Vec4 {
    let mut area = Vec3::ZERO;
    for &[a, b, c] in triangles {
        area += (b - a).cross(c - a);
    }
    let normal = area.try_normalize().expect("水面三角形为空或面积为零");
    let plane = normal.extend(-normal.dot(triangles[0][0]));

    plane
}

impl Mirror {
    /// 水面网格实体。调用方可用它查找当前帧的场景机关姿态。
    pub fn surface(&self) -> Entity {
        self.surface
    }

    /// 在 `sync` 前传入水面本帧使用的完整仿射变换。
    /// 倒影边界、裁剪面和涉水判定从同一份网格计算。
    pub fn set_surface_pose(&mut self, pose: Mat4) -> bool {
        if self.surface_pose == pose {
            return false;
        }
        let original = self.local_triangles.get_or_insert_with(|| self.triangles.clone());
        for (current, original) in self.triangles.iter_mut().zip(original) {
            *current = original.map(|p| pose.transform_point3(p));
        }
        self.plane = plane_of(&self.triangles);
        self.curved = self.triangles.iter().flatten().any(|v| self.plane.dot(v.extend(1.)).abs() >= 0.01);
        self.surface_pose = pose;
        self.pose_changed = true;
        true
    }

    // 陈留河床随山势变化。按相机附近河面三角形面积和距离拟合局部切面，
    // 原共面河道仍使用精确平面，所有岸线和波浪沿原网格渲染。
    fn tangent_plane(&self, eye: Vec3) -> Vec4 {
        let mut sum = Vec3::ZERO;
        let mut anchor = Vec3::ZERO;
        let mut weight = 0.;
        for &[a, b, c] in &self.triangles {
            let normal = (b - a).cross(c - a);
            let mid = (a + b + c) / 3.;
            let gain = 1. / (9. + eye.distance_squared(mid)).powi(2);
            let area = normal.length() * gain;
            anchor += mid * area;
            weight += area;
            sum += normal * gain;
        }
        let n = sum.normalize();
        n.extend(-n.dot(anchor / weight))
    }
    fn visible(&self, frustum: &Frustum, eye: Vec3, field: Option<&HeightField>) -> bool {
        // 大河面跨越多个地形格。仍有一角可能露出时，逐级细分，不以中心点代表整个水面。
        self.triangles.iter().any(|&tri| self.patch_visible(frustum, eye, field, tri, 0))
    }

    fn patch_visible(&self, frustum: &Frustum, eye: Vec3, field: Option<&HeightField>, tri: [Vec3; 3], splits: u8) -> bool {
        if frustum.half_spaces.iter().any(|h| tri.iter().all(|v| h.normal_d().dot(v.extend(1.)) < -self.wave.max(0.8))) {
            return false;
        }
        let Some(field) = field else {
            return true;
        };
        if terrain_blocks(eye, tri, self.wave, field, splits > 2) {
            return false;
        }
        let [a, b, c] = tri;
        // 小于四分之一个地形格或到达预算后，无法证明被遮住就绘制。
        let limit = 0.25 * field.step.min_element();
        if splits >= 6 || (splits >= 2 && (a - b).length_squared().max((b - c).length_squared()).max((c - a).length_squared()) < limit * limit) {
            return true;
        }
        let (ab, bc, ac) = ((a + b) * 0.5, (b + c) * 0.5, (a + c) * 0.5);
        [[a, ab, ac], [ab, b, bc], [ac, bc, c], [ab, bc, ac]].into_iter().any(|sub| self.patch_visible(frustum, eye, Some(field), sub, splits + 1))
    }

    fn touches(&self, feet: Vec3) -> bool {
        if !self.curved && self.plane.dot(feet.extend(1.)).abs() > 0.65 {
            return false;
        }
        self.triangles.iter().any(|&[a, b, c]| {
            let normal = if self.curved {
                let Some(n) = (b - a).cross(c - a).try_normalize() else { return false };
                if n.dot(feet - a).abs() > 0.65 {
                    return false;
                }
                n
            } else {
                self.plane.truncate()
            };
            let side = |p: Vec3, q: Vec3| normal.dot((q - p).cross(feet - p)) >= 0.;
            side(a, b) && side(b, c) && side(c, a)
        })
    }
}

// 以水面为斜近裁面，裁掉镜像相机和水之间的河床。反射矩阵作用于整台相机，含手性反转。
fn reflected_view(source: &Transform, projection: &PerspectiveProjection, plane: Vec4) -> (Transform, PerspectiveProjection) {
    let n = plane.truncate();
    let mut reflect = Mat4::from_mat3a(reflection_matrix(n));
    reflect.w_axis = (-2. * plane.w * n).extend(1.);
    let transform = Transform::from_matrix(reflect * source.to_matrix());
    let d = plane.dot(source.translation.extend(1.));
    let view_normal = source.rotation.inverse() * (-n * d.signum());
    let near_clip_plane = view_normal.extend(-d.abs().max(0.01));
    let projection = PerspectiveProjection { near_clip_plane, ..*projection };
    (transform, projection)
}

fn mirror_size(size: UVec2) -> UVec2 {
    UVec2::new(size.x.div_ceil(2), size.y.div_ceil(2)).max(UVec2::ONE)
}

fn mirror_image(images: &mut Assets<Image>, size: UVec2) -> Handle<Image> {
    // 主世界需要反射目标的尺寸信息，供相机在重新可见和窗口变化时更新投影。
    images.add(Image::new_target_texture(size.x, size.y, TextureFormat::Rgba16Float, None))
}

/// 注册水面材质与同步状态。装配和同步系统由游戏侧按自己的场景调度挂载。
pub struct WaterPlugin;

impl Plugin for WaterPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(MaterialPlugin::<Water>::default()).init_resource::<State>();
    }
}

/// 一次地图装配用到的场景数据。
pub struct Scene<'a> {
    /// 贴图与河床资源目录。
    pub prefix: &'a str,
    pub min: Vec2,
    pub size: Vec2,
    /// 场景包布局，着色器按此切到 WATER_SCENE_LAYOUT。
    pub scene_layout: bool,
    pub bed: Bed<'a>,
}

/// 河床高度来源：地图高度场，或资源目录下的 `river_bed.png`。
pub enum Bed<'a> {
    Texture,
    Heights(&'a [f32], [usize; 2]),
}

/// 贴图加载通道。主贴图走各游戏自己的场景贴图流程，法线与河床按线性采样，泡沫走美术贴图。
pub trait Textures {
    fn surface(&mut self, images: &mut Assets<Image>, file: &str) -> Handle<Image>;
    fn linear(&self, server: &AssetServer, file: &str) -> Handle<Image>;
    fn art(&self, server: &AssetServer, file: &str) -> Handle<Image>;
}

/// 主相机给水面装配用的数据。
pub struct MainView<'a> {
    pub entity: Entity,
    pub sky: Option<&'a Skybox>,
    pub fog: Option<&'a DistanceFog>,
    pub clear_color: ClearColorConfig,
    /// 主窗口的物理像素尺寸。
    pub size: UVec2,
}

/// 给每处水面建材质和倒影相机。`marker` 挂在倒影相机和回读实体上，游戏侧用它按场景清理。
pub fn prepare(
    commands: &mut Commands,
    rivers: &Query<(Entity, &River, &Mesh3d)>,
    view: MainView<'_>,
    server: &AssetServer,
    meshes: &Assets<Mesh>,
    materials: &mut Assets<Water>,
    buffers: &mut Assets<ShaderBuffer>,
    images: &mut Assets<Image>,
    scene: Scene<'_>,
    textures: &mut dyn Textures,
    marker: impl Bundle + Clone,
) {
    if rivers.is_empty() {
        return;
    }
    // 主相机看到场景和水，镜像相机只看到场景，不采样正在写入的反射纹理。
    commands.entity(view.entity).insert((RenderLayers::layer(0).with(WATER_LAYER), ScreenSpaceTransmission::default()));
    let bed = match scene.bed {
        Bed::Heights(heights, grid) => images.add(bed_heights(heights, grid)),
        Bed::Texture => textures.linear(server, "river_bed.png"),
    };
    let bed_domain = Vec4::new(scene.min.x, scene.min.y, scene.size.x.recip(), scene.size.y.recip());
    // 帧号计数只在支持存储缓冲的后端回读。WebGL2 没有存储缓冲，倒影按可见范围持续绘制。
    #[cfg(feature = "webgl-web")]
    let _ = buffers;
    #[cfg(not(feature = "webgl-web"))]
    let samples = {
        let mut buffer = ShaderBuffer::from(vec![0u32; 2 * rivers.iter().len()]);
        buffer.buffer_usage |= BufferUsages::COPY_SRC;
        let samples = buffers.add(buffer);
        commands.spawn((marker.clone(), WaterSamples::default(), Readback::buffer(samples.clone())))
            .observe(|event: On<ReadbackComplete>, mut values: Query<&mut WaterSamples>| {
                if let Ok(mut samples) = values.get_mut(event.entity) {
                    samples.0 = event.to_shader_type();
                }
            });
        samples
    };
    let mut diffuse = HashMap::new();
    let size = mirror_size(view.size);
    for (i, (entity, river, mesh)) in rivers.iter().enumerate() {
        let mesh = meshes.get(&mesh.0).expect("缺少水面网格");
        let triangles: Vec<_> = mesh.triangles().expect("水面网格格式错误").map(|t| t.vertices).collect();
        let plane = plane_of(&triangles);
        let curved = triangles.iter().flatten().any(|v| plane.dot(v.extend(1.)).abs() >= 0.01);
        let Some(bevy::mesh::VertexAttributeValues::Float32x4(colors)) = mesh.attribute(Mesh::ATTRIBUTE_COLOR) else { panic!("水面缺少波幅顶点色") };
        let wave = colors.iter().map(|rgba| rgba[1].abs()).fold(0., f32::max) * river.params[9][0].abs() * 1.5;
        let target = mirror_image(images, size);
        let main = diffuse.entry(river.texture).or_insert_with(|| textures.surface(images, &format!("{}.png", river.texture)));
        let water = materials.add(Water {
            diffuse: main.clone(),
            normal: textures.linear(server, &format!("{}.png", river.normal)),
            foam: textures.art(server, &format!("{}.png", river.foam)),
            reflection: target.clone(),
            bed: bed.clone(),
            params: river.params.map(Vec4::from_array),
            ripples: [Vec4::ZERO; 6],
            bed_domain,
            #[cfg(not(feature = "webgl-web"))]
            samples: samples.clone(),
            #[cfg(not(feature = "webgl-web"))]
            slot: (2 * i) as u32,
            key: WaterKey { scene_layout: scene.scene_layout, height_field: matches!(scene.bed, Bed::Heights(..)) },
        });
        commands.entity(entity).insert((MeshMaterial3d(water.clone()), RenderLayers::layer(WATER_LAYER))).remove::<River>();
        let mut mirror = commands.spawn((
            marker.clone(),
            EnvironmentView,
            Name::new(format!("水面反射 {}", i + 1)),
            Mirror {
                surface: entity, surface_pose: Mat4::IDENTITY, pose_changed: false, local_triangles: None,
                plane, curved, triangles, water, size, wave, slot: 2 * i, in_view: false, view_start: 0,
            },
            Camera3d::default(),
            Camera { order: -1 - i as isize, is_active: false, invert_culling: true, clear_color: view.clear_color.clone(), ..default() },
            RenderTarget::Image(target.into()),
            Hdr,
            Msaa::Off,
            Tonemapping::None,
            DebandDither::Disabled,
        ));
        if let Some(sky) = view.sky {
            mirror.insert(sky.clone());
        }
        if let Some(fog) = view.fog {
            mirror.insert(fog.clone());
        }
    }
}

/// 每帧同步的持续状态。
#[derive(Resource, Default)]
pub struct State {
    last_step: f32,
    previous_size: UVec2,
}

/// 每帧同步用到的输入。
pub struct SyncView<'a> {
    pub eye: &'a Transform,
    pub lens: &'a Projection,
    /// 主窗口的物理像素尺寸。
    pub size: UVec2,
    /// 相机、投影或地图自上次同步后是否变化。
    pub changed: bool,
    /// 画质开关自上次同步后是否变化。
    pub settings_changed: bool,
    /// 水面倒影是否启用。
    pub enabled: bool,
    /// 相机高于地表时的高度场，用于视线遮挡。
    pub field: Option<HeightField<'a>>,
    /// 涉水者的位置与速度。
    pub wader: Option<(Vec3, f32)>,
    pub time: &'a Time,
    pub frame: u32,
}

/// 同步倒影相机：可见性、斜裁面投影、遮挡反馈和涉水涟漪。
/// 镜像查询的过滤器由调用方给出，调用方可以据此与自己的主相机、角色查询共存。
pub fn sync<F: QueryFilter>(
    state: &mut State,
    mirrors: &mut Query<(&mut Mirror, &mut Camera, &mut RenderTarget, &mut Projection, &mut Transform), F>,
    images: &mut Assets<Image>,
    waters: &mut Assets<Water>,
    samples: Option<&WaterSamples>,
    view: SyncView<'_>,
) {
    let size = mirror_size(view.size);
    let (eye, lens) = (view.eye, view.lens);
    let now = view.time.elapsed_secs();
    let view_changed = view.changed || view.settings_changed || state.previous_size != size;
    state.previous_size = size;
    let mut camera_geometry = None;
    for (mut mirror, mut cam, mut target, mut proj, mut transform) in mirrors.iter_mut() {
        if view_changed || mirror.pose_changed {
            let (projection, frustum) = &*camera_geometry.get_or_insert_with(|| {
                let Projection::Perspective(projection) = lens else { panic!("水面反射需要透视主摄像机") };
                (projection, projection.compute_frustum(&GlobalTransform::from(*eye)))
            });
            mirror.pose_changed = false;
            if view.settings_changed {
                let mut water = waters.get_mut(&mirror.water).unwrap();
                water.params[10].z = if view.enabled { 1. } else { 0. };
            }
            let visible = view.enabled && mirror.visible(frustum, eye.translation, view.field.as_ref());
            mirror.in_view = visible;
            mirror.view_start = view.frame;
            if visible {
                if mirror.size != size {
                    let new_target = mirror_image(images, size);
                    waters.get_mut(&mirror.water).unwrap().reflection = new_target.clone();
                    *target = RenderTarget::Image(new_target.into());
                    mirror.size = size;
                }
                let plane = if mirror.curved { mirror.tangent_plane(eye.translation) } else { mirror.plane };
                let (reflected, oblique) = reflected_view(eye, projection, plane);
                transform.set_if_neq(reflected);
                *proj = Projection::Perspective(oblique);
            }
        }
        let needs_reflection = mirror.in_view
            && !samples.is_some_and(|s| s.hidden(mirror.slot, mirror.view_start, view.frame));
        if cam.is_active != needs_reflection {
            cam.is_active = needs_reflection;
        }
        if let Some((feet, speed)) = view.wader
            && mirror.in_view
            && speed > 0.
            && now - state.last_step >= 0.28
            && mirror.touches(feet)
        {
            let mut water = waters.get_mut(&mirror.water).unwrap();
            water.ripples.rotate_right(1);
            water.ripples[0] = Vec4::new(feet.x, feet.z, view.time.elapsed_secs_wrapped(), speed);
            state.last_step = now;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 原地图高度表的网格边长。
    const SIDE: usize = 513;

    fn square_field(heights: &[f32]) -> HeightField<'_> {
        HeightField { heights, grid: [SIDE; 2], min: Vec2::ZERO, step: Vec2::splat(900. / 512.) }
    }

    #[test]
    fn river_bed_preserves_signed_height_and_x_major_order() {
        let grid = [-2., 0.125, 7.3090825, 18.03644, 0., -0.01];
        let image = bed_heights(&grid, [2, 3]);
        assert_eq!(image.width(), 2);
        assert_eq!(image.height(), 3);
        let data = image.data.unwrap();
        let unpacked = data.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect::<Vec<_>>();
        assert_eq!(unpacked, [grid[0], grid[3], grid[1], grid[4], grid[2], grid[5]]);
    }

    #[test]
    fn visible_water_and_stale_feedback_keep_the_reflection() {
        let samples = WaterSamples(vec![100, 0, 100, 99, 100, 45]);
        assert!(samples.hidden(0, 20, 102));
        assert!(!samples.hidden(0, 100, 102));
        assert!(!samples.hidden(0, 20, 112));
        assert!(!samples.hidden(2, 20, 102));
        assert!(!samples.hidden(4, 20, 102));
        assert!(!samples.hidden(6, 20, 102));
    }

    #[test]
    fn terrain_keeps_an_open_channel_and_wave_crests_visible() {
        let eye = Vec3::new(12., 4., -20.);
        let water = [Vec3::new(55., 0., -20.), Vec3::new(55., 0., -32.), Vec3::new(60., 0., -20.)];
        let mut heights = vec![0.; SIDE * SIDE];
        assert!(!terrain_blocks(eye, water, 0., &square_field(&heights), false));
        heights[16 * SIDE..21 * SIDE].fill(3.);
        assert!(terrain_blocks(eye, water, 0., &square_field(&heights), false));
        assert!(!terrain_blocks(eye, water, 3., &square_field(&heights), false));
        for x in 16..21 {
            heights[x * SIDE + 11..x * SIDE + 13].fill(0.);
        }
        assert!(!terrain_blocks(eye, water, 0., &square_field(&heights), false));
    }

    #[test]
    fn distant_ridge_only_hides_water_behind_an_unbroken_silhouette() {
        let eye = Vec3::new(0., 4., -3.);
        let water = [Vec3::new(100., 0., -3.), Vec3::new(100., 0., -5.), Vec3::new(101., 0., -3.)];
        let mut heights = vec![0.; 104 * 8];
        // 原来的两个远处截面分别落在第 73 和第 82 格，跨过了窄山脊。
        heights[79 * 8..82 * 8].fill(1.2);
        let field = HeightField { heights: &heights, grid: [104, 8], min: Vec2::ZERO, step: Vec2::ONE };
        assert!(!terrain_blocks(eye, water, 0., &field, false));
        assert!(terrain_blocks(eye, water, 0., &field, true));
        assert!(!terrain_blocks(eye, water, 1., &field, true));
        assert!(!terrain_blocks(eye + Vec3::Y * 6., water, 0., &field, true));
        for x in 79..82 {
            heights[x * 8 + 4] = 0.;
        }
        let gap = HeightField { heights: &heights, grid: [104, 8], min: Vec2::ZERO, step: Vec2::ONE };
        assert!(!terrain_blocks(eye, water, 0., &gap, true));
    }

    #[test]
    fn water_plane_preserves_screen_position_and_clips_riverbed() {
        // 村口水渠带坡度，角色倒影与岸边物体须在各视角保持接触。
        let a = Vec3::new(465., 152., -94.);
        let plane = plane_of(&[[a, a + Vec3::new(10., -0.28, 0.), a + Vec3::new(0., -0.05, -10.)]]);
        let normal = plane.truncate();
        let eye = Transform::from_xyz(471., 155., -99.).looking_at(a, Vec3::Y);
        let lens = PerspectiveProjection { fov: 0.83, aspect_ratio: 16. / 9., ..default() };
        let (virtual_eye, oblique) = reflected_view(&eye, &lens, plane);
        let direct = lens.get_clip_from_view() * eye.to_matrix().inverse();
        let mirror = oblique.get_clip_from_view() * virtual_eye.to_matrix().inverse();
        let on_plane = mirror.project_point3(a);
        assert!(on_plane.truncate().distance(direct.project_point3(a).truncate()) < 0.0001);
        assert!((on_plane.z - 1.).abs() < 0.0001);
        assert!(mirror.project_point3(a - normal).z > 1.);
        assert!((0.0..1.0).contains(&mirror.project_point3(a + normal).z));
    }

    #[test]
    fn half_resolution_target_never_collapses() {
        assert_eq!(mirror_size(UVec2::new(1920, 1080)), UVec2::new(960, 540));
        assert_eq!(mirror_size(UVec2::new(1, 1)), UVec2::ONE);
        assert_eq!(mirror_size(UVec2::ZERO), UVec2::ONE);
    }

    #[test]
    fn moved_mesh_updates_reflection_and_clip_from_the_same_pose() {
        let original = [Vec3::ZERO, Vec3::X * 4., -Vec3::Z * 4.];
        let mut surface = Mirror {
            surface: Entity::PLACEHOLDER, surface_pose: Mat4::IDENTITY, pose_changed: false,
            local_triangles: None, plane: plane_of(&[original]), curved: false, triangles: vec![original],
            wave: 0., size: UVec2::ONE, water: Handle::default(), slot: 0, in_view: false, view_start: 0,
        };
        let pose = Mat4::from_translation(Vec3::new(7., 3., -4.)) * Mat4::from_rotation_x(0.16);
        assert!(surface.set_surface_pose(pose));
        assert!(surface.pose_changed);
        assert_eq!(surface.triangles[0], original.map(|p| pose.transform_point3(p)));
        let point = pose.transform_point3(Vec3::new(1., 0., -1.));
        let normal = surface.plane.truncate();
        let eye = Transform::from_xyz(9., 7., 2.).looking_at(point, Vec3::Y);
        let lens = PerspectiveProjection::default();
        let (reflected, oblique) = reflected_view(&eye, &lens, surface.plane);
        let clip = oblique.get_clip_from_view() * reflected.to_matrix().inverse();
        assert!((clip.project_point3(point).z - 1.).abs() < 1e-4);
        assert!(clip.project_point3(point - normal * 0.2).z > 1.);
        assert!((0. .. 1.).contains(&clip.project_point3(point + normal * 0.2).z));
        assert!(!surface.set_surface_pose(pose));
        assert!(surface.set_surface_pose(Mat4::IDENTITY));
        assert_eq!(surface.triangles[0], original);
    }
}
