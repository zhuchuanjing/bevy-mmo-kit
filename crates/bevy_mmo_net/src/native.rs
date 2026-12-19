//! 原生应用骨架与登录会话骨架。
//!
//! 窗口、资源根、非整块压缩贴图回读，以及连接、登录、名册、创角与选角。登录子协议、版本号、
//! 创角回执码的含义与选角后的读取顺序都由各游戏给出，引擎不内置任何游戏的规则、编号或资源目录。
use crate::roster::{AccountLogin, Create, Login, Role, RoleList, SignIn};
use crate::wire::{self, GameSocket};
use bevy::app::PluginGroupBuilder;
use bevy::prelude::*;
use bevy::window::WindowResolution;
use prost::Message;
use std::io;

/// 原生应用：默认插件、给定的资源根与窗口，并注册非整块压缩贴图的逐级回读。
pub fn app(title: &str, assets: &str, size: (u32, u32)) -> App {
    let mut app = App::new();
    app.add_plugins(plugins(title, assets, size)).add_plugins(bevy_mmo_core::original_astc::OriginalAstc);
    app
}

/// 默认插件加上游戏侧的资源根与主窗口。资源根由游戏侧传入，引擎不内置任何资源目录。
pub fn plugins(title: &str, assets: &str, (width, height): (u32, u32)) -> PluginGroupBuilder {
    DefaultPlugins.set(AssetPlugin { file_path: assets.to_owned(), ..default() }).set(WindowPlugin {
        primary_window: Some(Window {
            title: title.to_owned(),
            resolution: WindowResolution::new(width, height).with_scale_factor_override(1.),
            ..default()
        }),
        ..default()
    })
}

/// 登录包里的客户端版本号，由各游戏按自己的服务端填写。
#[derive(Clone, Copy, Default)]
pub struct Version {
    pub major: i32,
    pub minor: i32,
    pub revision: Option<i32>,
    pub build: Option<i32>,
}

/// 连接、登录并读到名册后的会话。名册之后的消息由各游戏按自己的协议读取。
pub struct Lobby {
    socket: GameSocket,
    pub roles: RoleList,
}

impl Lobby {
    /// 连接本机游戏服并登录。`subid` 是该游戏登录包的子协议。
    pub fn open(port: u16, account: &str, subid: i32, version: Version) -> io::Result<Self> {
        Self::sign_in(GameSocket::connect(port)?, account, "", subid, version)
    }

    /// 连接站点上的游戏服。令牌随登录包的密码字段送出，由游戏服向账号服务校验。
    pub fn open_site(site: &str, account: &str, token: &str, subid: i32, version: Version) -> io::Result<Self> {
        Self::sign_in(GameSocket::connect_site(site)?, account, token, subid, version)
    }

    fn sign_in(mut socket: GameSocket, account: &str, password: &str, subid: i32, version: Version) -> io::Result<Self> {
        let login = AccountLogin {
            account: account.to_owned(),
            password: password.to_owned(),
            major: version.major,
            minor: version.minor,
            revision: version.revision,
            build: version.build,
        };
        wire::send(&mut socket, 1, SignIn { subid, login })?;
        let roles = wire::recv(&mut socket, 203)?;
        Ok(Self { socket, roles })
    }

    /// 创角并返回游戏服的回执码，0 表示成功，成功后名册已刷新。回执码的含义由各游戏解释。
    pub fn create(&mut self, draft: Create) -> io::Result<i32> {
        wire::send(&mut self.socket, 1, Login { subid: 3, create: Some(draft), ..Default::default() })?;
        let status: Login = wire::recv(&mut self.socket, 1)?;
        let result = status.created.filter(|_| status.subid == 9).ok_or_else(|| io::Error::other("未收到创角确认"))?.result;
        if result == 0 {
            self.roles = wire::recv(&mut self.socket, 203)?;
        }
        Ok(result)
    }

    /// 发送选角请求。角色档案与进场通知由各游戏按自己的协议读取。
    pub fn select(&mut self, sn: i32) -> io::Result<()> {
        wire::send(&mut self.socket, 1, Login { subid: 5, select: Some(Role { sn: Some(sn) }), ..Default::default() })
    }

    /// 读取选角后的角色档案；被拒绝时按共用的回执解析。
    pub fn selected<T: Message + Default>(&mut self) -> io::Result<T> {
        bevy::tasks::futures_lite::future::block_on(crate::roster::selected(&mut self.socket))
    }

    pub fn socket(&mut self) -> &mut GameSocket {
        &mut self.socket
    }

    /// 交出连接，交给游戏侧自己的每帧收发。
    pub fn into_socket(self) -> GameSocket {
        self.socket
    }
}
