// 浏览器在主线程管理 WebSocket，ECS 仅保存连接编号。
use super::{Bytes, decode};
use std::io;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(js_namespace = bevy_mmo)]
extern "C" {
    #[wasm_bindgen(catch)]
    async fn connect(endpoint: String) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    async fn wait(id: u32) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    fn read(id: u32) -> Result<Option<js_sys::Uint8Array>, JsValue>;
    #[wasm_bindgen(catch)]
    fn write(id: u32, data: &[u8]) -> Result<(), JsValue>;
    fn close(id: u32);
    // 游戏服地址由网页给出：本机联调是回环端口，公网发布是正式站点的 wss 端点。
    fn game_endpoint(port: u16) -> String;
}

fn error(value: JsValue) -> io::Error {
    io::Error::other(value.as_string().unwrap_or_else(|| format!("{value:?}")))
}

pub struct GameSocket(u32);

impl GameSocket {
    pub async fn connect(port: u16) -> io::Result<Self> {
        let id = connect(game_endpoint(port)).await.map_err(error)?;
        Ok(Self(id.as_f64().ok_or_else(|| io::Error::other("无效的游戏连接"))? as u32))
    }

    pub async fn wait(&self) -> io::Result<()> {
        wait(self.0).await.map_err(error)?;
        Ok(())
    }

    pub fn start_play(&mut self) -> io::Result<()> {
        // 浏览器连接从建立起就是非阻塞的。
        Ok(())
    }

    pub fn read(&mut self) -> io::Result<Option<(u16, Bytes)>> {
        read(self.0).map_err(error)?.map(|packet| decode(packet.to_vec().into())).transpose()
    }

    pub fn write(&self, data: Vec<u8>) -> io::Result<()> {
        write(self.0, &data).map_err(error)
    }

    pub fn close(&mut self) -> io::Result<()> {
        close(self.0);
        Ok(())
    }
}

impl Drop for GameSocket {
    fn drop(&mut self) {
        close(self.0);
    }
}
