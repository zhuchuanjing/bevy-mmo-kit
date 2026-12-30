use super::*;
use bevy::prelude::*;

const GRID: [usize; 2] = [256, 128];
const FOOT: [f32; 9] = [64., 2., 0., 65., 2., 0., 64., 2., -1.];
const WALL_FACE: [f32; 9] = [65., 0., 0., 65., 0., -2., 65., 3., 0.];

fn words(v: [f32; 9]) -> Vec<u8> {
    v.into_iter().flat_map(f32::to_le_bytes).collect()
}

fn directory(body: &[u8]) -> (Vec<u8>, Vec<u8>, String) {
    let mut raw = WALL_INDEX.to_vec();
    raw.extend([0, 1, 128, 0, 1, 0, 0, 0]);
    raw.extend(Sha256::digest([]));
    raw.extend([1, 0, 0, 0]);
    raw.extend((body.len() as u32).to_le_bytes());
    raw.extend(Sha256::digest(body));
    let mut proof = SUPPORT_INDEX.to_vec();
    proof.extend(Sha256::digest([]));
    proof.extend(Sha256::digest(&raw));
    (raw, proof, format!("{:x}.bin", Sha256::digest(body)))
}

fn page() -> Vec<u8> {
    let mut wall = WALL.to_vec();
    wall.extend([0, 1, 128, 0, 1, 0, 0, 0]);
    wall.extend(Sha256::digest([]));
    wall.extend([16, 0, 255, 255, 3, 0, 0, 0, 0, 0, 0, 0]);
    wall.extend(words(WALL_FACE));
    let mut support = b"\xff\xff\xff\xffSRF1".to_vec();
    support.extend([1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0]);
    support.extend(words(FOOT));
    support.extend(2f32.to_le_bytes());
    support.extend(16384u32.to_le_bytes());
    support.extend([0, 0, 0, 1, 0, 0]);
    let mut body = BODY.to_vec();
    body.extend([1, 0, 0, 0]);
    body.extend((wall.len() as u32).to_le_bytes());
    body.extend((support.len() as u32).to_le_bytes());
    body.extend(wall);
    body.extend(support);
    body.extend([16, 0, 255, 255]);
    body.extend(1u64.to_le_bytes());
    body.extend([1, 60, 0, 0, 0, 0, 1, 0]);
    body
}

#[test]
fn page_is_required_only_where_nonempty_and_preserves_gate_order() {
    let data = page();
    let (mut raw, mut proof, file) = directory(&data);
    super::super::strip_walls(&mut raw, &[]).unwrap();
    support_index::strip(&mut proof, &[]).unwrap();
    assert!(super::super::strip_walls(&mut raw, &[0; 36]).is_err());
    assert!(support_index::strip(&mut proof, &[0; 44]).is_err());
    let p = Vec2::new(64.25, 0.25);
    let mut model = Models::read(&raw, &proof, GRID).unwrap();
    assert!(model.is_paged());
    assert!(model.ready_at(Vec2::splat(2.)));
    assert!(!model.ready_at(p));
    assert!(model.pending_pages(Vec2::ZERO, 2.).is_empty());
    assert_eq!(model.pending_pages(Vec2::new(63., 1.), 1.), [file.clone()]);
    assert!(model.obstructed(Vec2::new(63.98, 0.25), Vec2::new(0.1, 0.), &|_| 0.));
    let ray = Ray3d::new(Vec3::new(p.x, 5., -p.y), Dir3::NEG_Y);
    let pick =
        |m: &Models| m.pick_ground(ray, 10., &[0.; 4], [2, 2], Vec2::ZERO, Vec2::new(128., 64.));
    assert_eq!(pick(&model), None);
    let mut gate = WALL_FACE;
    for pos in gate.chunks_exact_mut(3) {
        pos[0] += 0.5;
    }
    let layer = Models::read(&words(gate), &[], GRID).unwrap();
    model.add_layer(&layer).unwrap();
    for _ in 0..2 {
        model.install_page(&file, &data).unwrap();
        model.install_page(&file, &data).unwrap();
        assert!(model.ready_at(p));
        assert_eq!(model.floor(p, 0.), 2.);
        assert_eq!(pick(&model).unwrap().y, 2.);
        let key = IVec2::new(16, -1);
        assert_eq!(model.walls[&key].expanded().len(), 6);
        model.remove_layer(&layer);
        assert_eq!(model.walls[&key].expanded().len(), 3);
        model.add_layer(&layer).unwrap();
        model.retain_pages(Vec2::ZERO, 2.);
        assert!(!model.ready_at(p));
        assert!(model.pages.is_empty());
        assert_eq!(model.walls[&key].expanded(), layer.walls[&key].expanded());
    }
    model.remove_layer(&layer);
    assert!(model.walls.is_empty());
}

#[test]
fn corrupted_pages_cannot_install_even_partially() {
    let data = page();
    let (raw, mut proof, file) = directory(&data);
    for n in 0..raw.len() {
        assert!(Models::read(&raw[..n], &proof, GRID).is_err());
    }
    let mut model = Models::read(&raw, &proof, GRID).unwrap();
    proof[40] ^= 1;
    assert!(Models::read(&raw, &proof, GRID).is_err());
    assert!(model.install_page("另一个场景", &data).is_err());
    for n in 0..data.len() {
        assert!(model.install_page(&file, &data[..n]).is_err());
    }
    let mut broken = data;
    *broken.last_mut().unwrap() = 1;
    assert!(model.install_page(&file, &broken).is_err());
    let (a, b, name) = directory(&broken);
    let mut model = Models::read(&a, &b, GRID).unwrap();
    assert!(model.install_page(&name, &broken).is_err());
    assert!(model.walls.is_empty());
    assert!(model.pages.is_empty());
    assert!(!model.ready_at(Vec2::new(65., 1.)));
}
