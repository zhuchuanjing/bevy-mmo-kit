//! 动作运行包按骨骼索引直接读取连续的平移、旋转和缩放通道。
use crate::skin::Track;
use serde::{Deserialize, Deserializer, de::{Error, SeqAccess, Visitor, value::SeqAccessDeserializer}};
use std::fmt;

fn decode(raw: &[u8]) -> Result<Vec<Track>, &'static str> {
    let read = |b: &[u8]| u32::from_le_bytes(b[..4].try_into().unwrap()) as usize;
    if raw.len() < 8 || &raw[..4] != b"TRK1" { return Err("动作索引头无效"); }
    let n = read(&raw[4..]);
    if n > (raw.len() - 8) / 12 { return Err("动作索引越界"); }
    let (table, mut data) = raw[8..].split_at(n * 12);
    fn keys<const N: usize>(src: &mut &[u8], count: usize) -> Result<Vec<[f32; N]>, &'static str> {
        if count > src.len() / (N * 4) { return Err("动作数据越界"); }
        let (bytes, rest) = src.split_at(count * N * 4);
        *src = rest;
        Ok(bytes.chunks_exact(N * 4).map(|row| std::array::from_fn(|i| {
            f32::from_le_bytes(row[4*i..4*i+4].try_into().unwrap())
        })).collect())
    }
    let mut tracks = Vec::with_capacity(n);
    for row in table.chunks_exact(12) {
        tracks.push(Track {
            t: keys(&mut data, read(row))?,
            q: keys(&mut data, read(&row[4..]))?,
            s: keys(&mut data, read(&row[8..]))?,
        });
    }
    if !data.is_empty() { return Err("动作数据存在多余字节"); }
    Ok(tracks)
}

pub(super) fn read<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Track>, D::Error> {
    struct Tracks;
    impl<'de> Visitor<'de> for Tracks {
        type Value = Vec<Track>;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("骨骼轨道列表或 TRK1 动作索引")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
            Vec::deserialize(SeqAccessDeserializer::new(seq))
        }
        fn visit_bytes<E: Error>(self, data: &[u8]) -> Result<Self::Value, E> {
            decode(data).map_err(E::custom)
        }
    }
    d.deserialize_any(Tracks)
}

#[test]
fn preserves_bits_and_empty_bones() {
    let mut bytes = b"TRK1".to_vec();
    for n in [2u32, 0, 0, 0, 1, 1, 1] { bytes.extend(n.to_le_bytes()); }
    for x in [0f32, -0., 1., 2., 0., 3., 4., 5., 6., 0., 7., 8., 9.] { bytes.extend(x.to_le_bytes()); }
    let v = decode(&bytes).unwrap();
    assert!(v[0].q.is_empty());
    assert_eq!(v[1].t[0][1].to_bits(), (-0f32).to_bits());
    assert_eq!(v[1].q[0], [0.,3.,4.,5.,6.]);
    assert_eq!(v[1].s[0], [0.,7.,8.,9.]);
    for i in 0..bytes.len() { assert!(decode(&bytes[..i]).is_err()); }
    bytes.push(0);
    assert!(decode(&bytes).is_err());
}
