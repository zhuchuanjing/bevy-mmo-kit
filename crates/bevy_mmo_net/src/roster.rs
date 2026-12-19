// 登录与角色列表只读取两端实际共用的字段，进入地图后的角色数据由游戏自己解释。
use crate::wire::{self, GameSocket};
use prost::Message;
use std::io;

#[derive(Message, Clone)]
pub struct Role {
    #[prost(int32, optional, tag = "1")]
    pub sn: Option<i32>,
}
#[derive(Message, Clone)]
pub struct Create {
    #[prost(string, required, tag = "1")]
    pub name: String,
    #[prost(int32, required, tag = "2")]
    pub gender: i32,
    #[prost(int32, required, tag = "3")]
    pub occupation: i32,
    #[prost(int32, required, tag = "4")]
    pub face: i32,
    #[prost(int32, required, tag = "5")]
    pub hair: i32,
    #[prost(int32, required, tag = "6")]
    pub camp: i32,
}
#[derive(Message, Clone)]
pub struct Reply {
    #[prost(int32, required, tag = "1")]
    pub result: i32,
    #[prost(int32, optional, tag = "2")]
    pub sn: Option<i32>,
}
#[derive(Message, Clone)]
pub struct Login {
    #[prost(int32, required, tag = "1")]
    pub subid: i32,
    #[prost(message, optional, tag = "3")]
    pub create: Option<Create>,
    #[prost(message, optional, tag = "4")]
    pub list: Option<Role>,
    #[prost(message, optional, tag = "5")]
    pub select: Option<Role>,
    #[prost(message, optional, tag = "6")]
    pub remove: Option<Role>,
    #[prost(message, optional, tag = "8")]
    pub selected: Option<Reply>,
    #[prost(message, optional, tag = "9")]
    pub created: Option<Reply>,
    #[prost(message, optional, tag = "10")]
    pub removed: Option<Reply>,
    #[prost(message, optional, tag = "13")]
    pub restore: Option<Role>,
    #[prost(message, optional, tag = "14")]
    pub restored: Option<Reply>,
}
#[derive(Message)]
pub struct RoleBase {
    #[prost(int32, required, tag = "1")]
    pub gender: i32,
    #[prost(int32, required, tag = "2")]
    pub job: i32,
    #[prost(int32, required, tag = "3")]
    pub face: i32,
    #[prost(int32, required, tag = "4")]
    pub hair: i32,
    #[prost(int32, required, tag = "5")]
    pub level: i32,
    #[prost(int32, required, tag = "8")]
    pub camp: i32,
    #[prost(int32, required, tag = "26")]
    pub misc_attr: i32,
    // 两款游戏 PlayerBase 的第 33 字段。DBPlayerList.savetime 还会记录待删除时间。
    #[prost(uint32, required, tag = "33")]
    pub last_login_time: u32,
}

#[derive(Message)]
struct RosterItem {
    #[prost(int32, required, tag = "1")]
    id: i32,
}

#[derive(Message)]
pub struct RosterEquipment {
    #[prost(int32, repeated, tag = "1")]
    slots: Vec<i32>,
    #[prost(message, repeated, tag = "2")]
    items: Vec<RosterItem>,
}

#[derive(Message)]
pub struct RoleList {
    #[prost(int32, repeated, tag = "3")]
    pub sn: Vec<i32>,
    #[prost(string, repeated, tag = "4")]
    pub names: Vec<String>,
    #[prost(message, repeated, tag = "5")]
    pub base: Vec<RoleBase>,
    #[prost(message, repeated, tag = "6")]
    pub equip: Vec<RosterEquipment>,
    #[prost(int32, repeated, tag = "8")]
    pub active: Vec<i32>,
    #[prost(uint32, repeated, tag = "9")]
    pub saved_at: Vec<u32>,
}

impl RoleList {
    // DBPlayerList.equip 与 sn 按下标配对。ItemArray.index 是装备部位，不能用物品排列顺序代替。
    pub fn equipment(&self) -> io::Result<Vec<Vec<(i32, i32)>>> {
        if self.sn.len() != self.equip.len() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "角色列表装备数量不一致"));
        }
        self.sn.iter().zip(&self.equip).map(|(sn, gear)| {
            let mut slots = std::collections::BTreeMap::new();
            if gear.slots.len() != gear.items.len() {
                return Err(io::Error::new(io::ErrorKind::InvalidData, format!("角色 {sn} 装备部位与物品数量不一致")));
            }
            for (&slot, item) in gear.slots.iter().zip(&gear.items) {
                if slot < 0 || item.id <= 0 || slots.insert(slot, item.id).is_some() {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, format!("角色 {sn} 装备部位 {slot} 或物品 {} 无效", item.id)));
                }
            }
            Ok(slots.into_iter().collect())
        }).collect()
    }
}

#[derive(Message)]
pub struct SignIn {
    #[prost(int32, required, tag = "1")]
    pub subid: i32,
    #[prost(message, required, tag = "2")]
    pub login: AccountLogin,
}

#[derive(Message)]
pub struct AccountLogin {
    #[prost(string, required, tag = "1")]
    pub account: String,
    #[prost(string, required, tag = "2")]
    pub password: String,
    #[prost(int32, required, tag = "3")]
    pub major: i32,
    #[prost(int32, required, tag = "4")]
    pub minor: i32,
    #[prost(int32, optional, tag = "5")]
    pub revision: Option<i32>,
    #[prost(int32, optional, tag = "6")]
    pub build: Option<i32>,
}

/// 两款游戏都在 1/5 后直接发送 201 档案，只有拒绝选角时才返回 1/8。
pub async fn selected<T: Message + Default>(socket: &mut GameSocket) -> io::Result<T> {
    let (id, body) = wire::response(socket).await?;
    match id {
        201 => Ok(T::decode(body)?),
        1 => {
            let reply = Login::decode(body)?;
            match (reply.subid, reply.selected) {
                (8, Some(Reply { result: 1, .. })) => Err(io::Error::other("角色已在线或当前不可进入")),
                (8, Some(Reply { result, .. })) if result != 0 => Err(io::Error::other(format!("选角失败，游戏服返回 {result}"))),
                _ => Err(io::Error::new(io::ErrorKind::InvalidData, format!("选角回执无效，子协议 {}", reply.subid))),
            }
        }
        _ => Err(io::Error::new(io::ErrorKind::InvalidData, format!("选角后应收到角色档案或登录回执，实际协议 {id}"))),
    }
}

fn check_change(reply: Login, sn: i32, removed: bool) -> io::Result<()> {
    let result = match (removed, reply.subid, reply.removed, reply.restored) {
        (true, 10, Some(result), None) | (false, 14, None, Some(result)) => result,
        _ => return Err(io::Error::new(io::ErrorKind::InvalidData, format!("角色 {sn} 状态回执不符，子协议 {}", reply.subid))),
    };
    if result.sn != Some(sn) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("角色状态回执编号不符，期望 {sn}，实际 {:?}", result.sn)));
    }
    match result.result {
        0 => Ok(()),
        5 if removed => Err(io::Error::other("不能删除身为军团长的角色")),
        _ if removed => Err(io::Error::other("角色仍在线或已经删除")),
        _ => Err(io::Error::other("恢复期限已过或角色状态已改变")),
    }
}

/// 只消费操作回执。何时刷新名册、返回首页以及是否开放恢复由各游戏决定。
pub async fn set_removed(socket: &mut GameSocket, sn: i32, removed: bool) -> io::Result<()> {
    let role = Some(Role { sn: Some(sn) });
    let request = if removed { Login { subid: 6, remove: role, ..Default::default() } } else { Login { subid: 13, restore: role, ..Default::default() } };
    wire::send(socket, 1, request)?;
    check_change(wire::receive(socket, 1).await?, sn, removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equipment_preserves_empty_roles_and_rejects_misaligned_arrays() {
        // 原协议的非 packed int32 和附带其他字段的 Item。
        let mut list = RoleList::decode(&[24u8, 10, 24, 11, 50, 0, 50, 14, 8, 7, 8, 3, 18, 4, 8, 42, 24, 1, 18, 2, 8, 7][..]).unwrap();
        assert_eq!(list.equipment().unwrap(), vec![vec![], vec![(3, 7), (7, 42)]]);
        for slot in [7, -1] {
            list.equip[1].slots[1] = slot;
            assert!(list.equipment().is_err());
        }
        list.equip[1].slots[1] = 3;
        list.equip[1].items[1].id = 0;
        assert!(list.equipment().is_err());
        list.equip[1].items.pop();
        assert!(list.equipment().is_err());
        list.equip.pop();
        assert!(list.equipment().is_err());
    }

    #[test]
    fn change_must_match_role_action_and_result() {
        let ok = Some(Reply { sn: Some(72), result: 0 });
        let removed = Login { subid: 10, removed: ok.clone(), ..Default::default() };
        let restored = Login { subid: 14, restored: ok.clone(), ..Default::default() };
        assert!(check_change(removed.clone(), 72, true).is_ok());
        assert!(check_change(restored.clone(), 72, false).is_ok());
        assert!(check_change(removed.clone(), 71, true).is_err());
        assert!(check_change(removed.clone(), 72, false).is_err());
        assert!(check_change(Login { subid: 10, ..restored }, 72, true).is_err());
        assert!(check_change(Login { restored: ok, ..removed.clone() }, 72, true).is_err());
        assert!(check_change(Login { removed: Some(Reply::default()), ..removed.clone() }, 72, true).is_err());
        let refused = Login { removed: Some(Reply { sn: Some(72), result: 5 }), ..removed };
        assert!(check_change(refused, 72, true).unwrap_err().to_string().contains("军团长"));
    }

    #[test]
    fn login_time_is_independent_of_save_and_removal_time() {
        // 两条 base_data(5)，时间分别为 125 和 123。savetime(9) 顺序相反。
        let packet = [0x2a, 3, 0x88, 2, 125, 0x2a, 3, 0x88, 2, 123, 0x48, 126, 0x48, 127];
        let list = RoleList::decode(packet.as_slice()).unwrap();
        assert_eq!(list.base.iter().map(|b| b.last_login_time).collect::<Vec<_>>(), [125, 123]);
        assert_eq!(list.saved_at, [126, 127]);
    }
}
