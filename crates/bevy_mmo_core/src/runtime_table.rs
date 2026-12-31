//! RDT1 只读资源表。按 Serde 的目标类型直接生成结果，字符串从输入借用。
//! 字典和字段布局仅在一次解析期间存在，文件之间没有加载次序依赖。
use serde::de::{
    self, Deserialize, DeserializeSeed, MapAccess, SeqAccess, Visitor,
    value::{BorrowedStrDeserializer, Error},
};
use serde::forward_to_deserialize_any;
use std::io;

type Result<T> = std::result::Result<T, Error>;
fn invalid(message: &str) -> Error {
    de::Error::custom(message)
}

/// 不接受文本、未知版本和尾随数据。允许目标类型借用字符串。
pub fn decode<'de, T: Deserialize<'de>>(data: &'de [u8]) -> io::Result<T> {
    unpack(data).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

struct Input<'a>(&'a [u8]);

impl<'a> Input<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (bytes, tail) = self.0.split_at_checked(n).ok_or_else(|| invalid("运行表数据截断"))?;
        self.0 = tail;
        Ok(bytes)
    }
    fn bytes<const N: usize>(&mut self) -> Result<[u8; N]> {
        Ok(self.take(N)?.try_into().unwrap())
    }
    fn byte(&mut self) -> Result<u8> {
        Ok(self.bytes::<1>()?[0])
    }
    fn size(&mut self) -> Result<usize> {
        Ok(match self.byte()? {
            255 => return Err(invalid("运行表长度标记错误")),
            254 => u32::from_le_bytes(self.bytes()?) as usize,
            253 => u16::from_le_bytes(self.bytes()?) as usize,
            n => n as usize,
        })
    }
    fn count(&mut self) -> Result<usize> {
        let n = self.size()?;
        if n > self.0.len() {
            return Err(invalid("运行表条数超过剩余字节"));
        }
        Ok(n)
    }
    fn text(&mut self) -> Result<&'a str> {
        let n = self.size()?;
        std::str::from_utf8(self.take(n)?).map_err(|_| invalid("运行表 UTF-8 错误"))
    }
    fn strings(&mut self) -> Result<Vec<&'a str>> {
        let n = self.count()?;
        (0..n).map(|_| self.text()).collect()
    }
}

fn unpack<'de, T: Deserialize<'de>>(data: &'de [u8]) -> Result<T> {
    let mut input = Input(data);
    if input.take(4)? != b"RDT1" {
        return Err(invalid("运行表版本不符"));
    }
    let n = u32::from_le_bytes(input.bytes()?) as usize;
    let crc = u32::from_le_bytes(input.bytes()?);
    if n != input.0.len() || crc32fast::hash(input.0) != crc {
        return Err(invalid("运行表长度或校验失败"));
    }
    let pool = input.strings()?;
    let layouts: Vec<_> = (0..input.count()?).map(|_| input.strings()).collect::<Result<_>>()?;
    let mut reader = Reader { input, pool: &pool, layouts: &layouts, depth: 0 };
    let value = T::deserialize(&mut reader)?;
    if !reader.input.0.is_empty() {
        return Err(invalid("运行表尾部有未读取数据"));
    }
    Ok(value)
}

struct Reader<'a, 'de> {
    input: Input<'de>,
    pool: &'a [&'de str],
    layouts: &'a [Vec<&'de str>],
    depth: u8,
}

struct Entries<'r, 'a, 'de> {
    reader: &'r mut Reader<'a, 'de>,
    keys: Option<&'a [&'de str]>,
    left: usize,
    pending: bool,
}

impl<'de> SeqAccess<'de> for Entries<'_, '_, 'de> {
    type Error = Error;
    fn next_element_seed<T: DeserializeSeed<'de>>(&mut self, seed: T) -> Result<Option<T::Value>> {
        if self.left == 0 {
            return Ok(None);
        }
        self.left -= 1;
        seed.deserialize(&mut *self.reader).map(Some)
    }
    fn size_hint(&self) -> Option<usize> {
        Some(self.left)
    }
}

impl<'de> MapAccess<'de> for Entries<'_, '_, 'de> {
    type Error = Error;
    fn next_key_seed<T: DeserializeSeed<'de>>(&mut self, seed: T) -> Result<Option<T::Value>> {
        if self.pending {
            return Err(invalid("字段值尚未读取"));
        }
        if self.left == 0 {
            return Ok(None);
        }
        let key = match self.keys {
            Some(keys) => keys[keys.len() - self.left],
            None => self.reader.input.text()?,
        };
        self.pending = true;
        seed.deserialize(Key(key)).map(Some)
    }
    fn next_value_seed<T: DeserializeSeed<'de>>(&mut self, seed: T) -> Result<T::Value> {
        if !self.pending {
            return Err(invalid("缺少运行表字段名"));
        }
        self.pending = false;
        self.left -= 1;
        seed.deserialize(&mut *self.reader)
    }
    fn size_hint(&self) -> Option<usize> {
        Some(self.left)
    }
}

// 同一字段在字典中保留原拼写，只有数字键类型的调用方才转换。
struct Key<'de>(&'de str);
macro_rules! numeric_keys {
    ($($method:ident => $visit:ident),*) => {$(
        fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            visitor.$visit(self.0.parse().map_err(|_| invalid("运行表数字键错误"))?)
        }
    )*};
}
impl<'de> de::Deserializer<'de> for Key<'de> {
    type Error = Error;
    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        visitor.visit_borrowed_str(self.0)
    }
    numeric_keys!(deserialize_i8=>visit_i8, deserialize_i16=>visit_i16, deserialize_i32=>visit_i32,
        deserialize_i64=>visit_i64, deserialize_u8=>visit_u8, deserialize_u16=>visit_u16,
        deserialize_u32=>visit_u32, deserialize_u64=>visit_u64, deserialize_bool=>visit_bool);
    fn deserialize_enum<V: Visitor<'de>>(self, _: &'static str, _: &'static [&'static str], v: V) -> Result<V::Value> {
        v.visit_enum(BorrowedStrDeserializer::new(self.0))
    }
    forward_to_deserialize_any! { f32 f64 char str string bytes byte_buf option unit unit_struct
    newtype_struct seq tuple tuple_struct map struct identifier ignored_any }
}

impl<'de> de::Deserializer<'de> for &mut Reader<'_, 'de> {
    type Error = Error;
    fn deserialize_any<V: Visitor<'de>>(self, v: V) -> Result<V::Value> {
        let tag = self.input.byte()?;
        match tag {
            0 => v.visit_unit(),
            1 | 2 => v.visit_bool(tag == 2),
            3 => v.visit_u64(u16::from_le_bytes(self.input.bytes()?) as u64),
            4 => v.visit_u64(u32::from_le_bytes(self.input.bytes()?) as u64),
            5 => v.visit_u64(u64::from_le_bytes(self.input.bytes()?)),
            6 => v.visit_i64(self.input.byte()? as i8 as i64),
            7 => v.visit_i64(i64::from_le_bytes(self.input.bytes()?)),
            8 | 9 => v.visit_f64((tag - 8) as f64),
            10 | 11 => {
                let value = if tag == 10 { f32::from_le_bytes(self.input.bytes()?) as f64 } else { f64::from_le_bytes(self.input.bytes()?) };
                if !value.is_finite() {
                    return Err(invalid("运行表浮点值非有限"));
                }
                v.visit_f64(value)
            }
            12 => {
                let id = self.input.size()?;
                v.visit_borrowed_str(self.pool.get(id).ok_or_else(|| invalid("运行表字符串越界"))?)
            }
            13 => v.visit_borrowed_str(self.input.text()?),
            17..=28 => {
                const SCALE: [f64; 12] = [1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12];
                v.visit_f64(i32::from_le_bytes(self.input.bytes()?) as f64 / SCALE[(tag - 17) as usize])
            }
            29 => v.visit_i64(i16::from_le_bytes(self.input.bytes()?) as i64),
            30 => v.visit_i64(i32::from_le_bytes(self.input.bytes()?) as i64),
            128..=255 => v.visit_u64((tag - 128) as u64),
            14..=16 | 32..=127 => {
                if self.depth >= 96 {
                    return Err(invalid("运行表嵌套过深"));
                }
                let keys = if tag == 16 || tag >= 64 {
                    let id = if tag == 16 { self.input.size()? } else { (tag - 64) as usize };
                    Some(self.layouts.get(id).ok_or_else(|| invalid("运行表布局越界"))?.as_slice())
                } else {
                    None
                };
                let left = match keys {
                    Some(keys) => keys.len(),
                    None if tag >= 32 => (tag - 32) as usize,
                    None => self.input.count()?,
                };
                if left > self.input.0.len() {
                    return Err(invalid("运行表记录截断"));
                }
                self.depth += 1;
                let mut items = Entries { reader: self, keys, left, pending: false };
                let value = if tag == 14 || (32..64).contains(&tag) { v.visit_seq(&mut items)? } else { v.visit_map(&mut items)? };
                if items.left != 0 {
                    return Err(invalid("运行表字段数或数组长度不符"));
                }
                self.depth -= 1;
                Ok(value)
            }
            _ => Err(invalid("运行表类型标记无效")),
        }
    }
    fn deserialize_option<V: Visitor<'de>>(self, v: V) -> Result<V::Value> {
        if self.input.0.first() == Some(&0) {
            self.input.byte()?;
            v.visit_none()
        } else {
            v.visit_some(self)
        }
    }
    fn deserialize_newtype_struct<V: Visitor<'de>>(self, _: &'static str, v: V) -> Result<V::Value> {
        v.visit_newtype_struct(self)
    }
    fn deserialize_enum<V: Visitor<'de>>(self, _: &'static str, _: &'static [&'static str], v: V) -> Result<V::Value> {
        v.visit_enum(BorrowedStrDeserializer::new(<&str>::deserialize(self)?))
    }
    forward_to_deserialize_any! { bool i8 i16 i32 i64 u8 u16 u32 u64 f32 f64 char str string bytes
    byte_buf unit unit_struct seq tuple tuple_struct map struct identifier ignored_any }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn packet(body: &[u8]) -> Vec<u8> {
        let mut buf = b"RDT1".to_vec();
        buf.extend((body.len() as u32).to_le_bytes());
        buf.extend(crc32fast::hash(body).to_le_bytes());
        buf.extend(body);
        buf
    }

    #[test]
    fn shared_layout_borrowed_strings_and_numbers() {
        #[derive(serde::Deserialize)]
        struct Record<'a> {
            id: u32,
            s: &'a str,
            x: Option<&'a str>,
        }
        // 与 tools/test_runtime_table.py 使用同一组编码字节。
        let mut raw = vec![1, 9];
        raw.extend("字典表".as_bytes());
        raw.extend(b"\x01\x03\x02id\x01s\x01x\x23\x40\x81\x0c\0\x0d\0\x40\x82\x0c\0\x0d\0\x0d\0");
        let data = packet(&raw);
        let (a, b, c): (Record, Record, &str) = decode(&data).unwrap();
        assert_eq!((a.id, b.id, a.s, a.x, c), (1, 2, "字典表", Some(""), ""));
        assert_eq!(a.s.as_ptr(), b.s.as_ptr());
        let m: BTreeMap<i32, Option<u8>> = decode(&packet(b"\0\0\x0f\x02\x02-3\0\x014\x85")).unwrap();
        assert_eq!(m, BTreeMap::from([(-3, None), (4, Some(5))]));
        let d: f64 = decode(&packet(&[0, 0, 17, 1, 0, 0, 0])).unwrap();
        assert_eq!(d, 0.1);
    }

    #[test]
    fn rejects_malformed_and_extra_data() {
        let mut valid = packet(&[0, 0, 128]);
        for end in 0..valid.len() {
            assert!(decode::<u32>(&valid[..end]).is_err());
        }
        valid[14] ^= 1;
        assert!(decode::<u32>(&valid).is_err());
        for raw in [&[0, 0, 64][..], &[0, 0, 12, 0], &[0, 0, 13, 1, 255], &[0, 0, 31], &[0, 0, 32, 128], &[0, 0, 14, 254, 255, 255, 255, 255], &[0, 0, 33]] {
            assert!(decode::<de::IgnoredAny>(&packet(raw)).is_err());
        }
        let mut nested = vec![0, 0];
        nested.extend([33; 97]);
        nested.push(0);
        assert!(decode::<de::IgnoredAny>(&packet(&nested)).is_err());
        assert!(decode::<u8>(&packet(&[0, 0, 6, 255])).is_err());
    }
}
