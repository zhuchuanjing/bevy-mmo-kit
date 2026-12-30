//! ALD1 仅携带指向原角色网格的中、远档三角面。相同装扮的所有角色及描边共享此数据。
use bevy::prelude::Component;
use serde::{
    Deserialize, Deserializer,
    de::{Error, SeqAccess, Visitor},
};
use std::{fmt, sync::Arc};

#[derive(Component, Clone)]
pub struct ActorLod(Arc<[u8]>);

impl<'de> Deserialize<'de> for ActorLod {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Data;
        impl<'de> Visitor<'de> for Data {
            type Value = ActorLod;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("ALD1 角色索引")
            }
            fn visit_bytes<E: Error>(self, data: &[u8]) -> Result<Self::Value, E> {
                if data.len() < 12 || !data.starts_with(b"ALD1") {
                    return Err(E::custom("角色索引缺少 ALD1 标记或档位"));
                }
                Ok(ActorLod(Arc::from(&data[4..])))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut rows: A) -> Result<Self::Value, A::Error> {
                let mut bytes = Vec::with_capacity(rows.size_hint().unwrap_or(0));
                while let Some(b) = rows.next_element::<u8>()? {
                    bytes.push(b);
                }
                self.visit_bytes(&bytes)
            }
        }
        d.deserialize_bytes(Data)
    }
}

impl ActorLod {
    pub fn indices(&self, vertices: usize, source: usize) -> Result<[Vec<u32>; 2], String> {
        let mut bytes = self.0.as_ref();
        let mut last = source;
        let mut out = [Vec::new(), Vec::new()];
        let width = if vertices <= 65536 { 2 } else { 4 };
        for slot in &mut out {
            let (head, rest) = bytes.split_at_checked(4).ok_or("ALD1 缺少档位长度")?;
            bytes = rest;
            let n = u32::from_le_bytes(head.try_into().unwrap()) as usize;
            if n == 0 {
                continue;
            }
            if n >= last || !n.is_multiple_of(3) || n > bytes.len() / width {
                return Err(format!(
                    "ALD1 索引数量 {n}，上一级 {last}，剩余 {} 字节",
                    bytes.len()
                ));
            }
            last = n;
            let (raw, rest) = bytes.split_at(n * width);
            bytes = rest;
            slot.reserve_exact(n);
            for item in raw.chunks_exact(width) {
                let i = if width == 2 {
                    u16::from_le_bytes(item.try_into().unwrap()) as u32
                } else {
                    u32::from_le_bytes(item.try_into().unwrap())
                };
                if i as usize >= vertices {
                    return Err(format!("ALD1 索引 {i} 超过顶点数 {vertices}"));
                }
                slot.push(i);
            }
        }
        if !bytes.is_empty() {
            return Err(format!("ALD1 多出 {} 字节", bytes.len()));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_skin_indices_and_rejects_malformed_levels() {
        let lod = ActorLod(Arc::from([3, 0, 0, 0, 0, 0, 2, 0, 1, 0, 0, 0, 0, 0]));
        assert_eq!(lod.indices(3, 6).unwrap(), [vec![0, 2, 1], vec![]]);
        assert!(lod.indices(2, 6).is_err());
        assert!(lod.indices(3, 3).is_err());
        assert!(lod.indices(65537, 6).is_err());
        let invalid = ActorLod(Arc::from([0, 0, 0, 0, 0, 0, 0, 0, 0]));
        assert!(invalid.indices(3, 3).is_err());
    }
}
