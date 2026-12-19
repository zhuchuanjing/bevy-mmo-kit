use bevy::{
    prelude::*,
    render::{
        render_resource::{TextureDataOrder, TextureViewDescriptor, TextureViewDimension},
        renderer::{RenderDevice, RenderQueue},
        texture::FallbackImage,
    },
};

pub(super) fn prepare_array_default(
    mut images: ResMut<FallbackImage>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
) {
    let image = &mut images.d2_array;
    let mut desc = image.texture_descriptor.clone();
    // Bevy 0.20 默认数组图只有一层，GLES 会把它分配为 TEXTURE_2D。
    // 保留原来的白色与采样器，用两层存储使可选材质的数组槽实际绑定 TEXTURE_2D_ARRAY。
    desc.size.depth_or_array_layers = 2;
    let texture =
        device.create_texture_with_data(&queue, &desc, TextureDataOrder::default(), &[255; 8]);
    let view = TextureViewDescriptor {
        dimension: Some(TextureViewDimension::D2Array),
        array_layer_count: Some(2),
        ..default()
    };
    image.texture_view = texture.create_view(&view);
    image.texture = texture;
    image.texture_descriptor = desc;
    image.texture_view_descriptor = Some(view);
}
