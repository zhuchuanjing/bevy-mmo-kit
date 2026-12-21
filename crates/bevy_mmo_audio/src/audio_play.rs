//! 音频播放层：声源组件、音量平衡、界面音效池、播放进度记录与已加载资源的保活表。
//! 曲目表、通道音量设置与音效编号由游戏侧给出，引擎不读任何游戏的资源目录。
use bevy::{
    audio::{AudioSource, Volume},
    platform::time::Instant,
    prelude::*,
};

#[cfg(not(target_arch = "wasm32"))]
pub use bevy::audio::{AudioSink, AudioSinkPlayback};
#[cfg(target_arch = "wasm32")]
pub use crate::worklet::AudioSink;

/// 一个声源。`channel` 是游戏侧的音量分组，`gain` 是距离与事件增益。
#[derive(Component)]
pub struct Voice {
    pub channel: usize,
    pub gain: f32,
}

/// 需要按时间淡入淡出或按时长循环的声源。
#[derive(Component)]
pub struct Track {
    pub fade_in: bool,
    pub fade_out: bool,
    pub repeat: bool,
    pub duration: f32,
    /// 交叉淡出时音量归零的时刻。
    pub cut: Option<f64>,
}

/// 在 `{folder}/{file}` 生成一个声源，初始音量是播放设置音量、增益与通道音量之积。
pub fn start(
    commands: &mut Commands,
    assets: &AssetServer,
    folder: &str,
    file: &str,
    channel: usize,
    gain: f32,
    channel_gain: f32,
    settings: PlaybackSettings,
) -> Entity {
    commands
        .spawn((
            Name::new(format!("音频 {file}")),
            Voice { channel, gain },
            AudioPlayer::new(assets.load(format!("{folder}/{file}"))),
            settings.with_volume(Volume::Linear(settings.volume.to_linear() * gain * channel_gain)),
        ))
        .id()
}

/// 已加载音频的保活表。声源播完后句柄释放，Bevy 会立刻把资源移出内存，同一个文件下次播放要
/// 重新读盘，网页端还要重新下载，技能、界面与动作声源都是一次性播放，于是每次都在付这份代价。
/// 这里按字节预算保留最近用到的强句柄，超出预算按最久未用淘汰；正在播放的声源自己持有句柄，
/// 淘汰不会打断它。
#[derive(Resource)]
pub struct Retained {
    budget: usize,
    tick: u64,
    entries: Vec<Entry>,
}

struct Entry {
    path: String,
    handle: Handle<AudioSource>,
    bytes: usize,
    used: u64,
}

impl Default for Retained {
    fn default() -> Self {
        Self::new(Self::BUDGET)
    }
}

impl Retained {
    /// 保活预算。经典版全部音频原件 163M，常驻会白占内存，32M 足够盖住正在用的曲目与音效。
    pub const BUDGET: usize = 32 << 20;

    pub fn new(budget: usize) -> Self {
        Self { budget, tick: 0, entries: Vec::new() }
    }

    /// 记下这次播放用到的资源，同一个路径只留一份句柄。
    pub fn hold(&mut self, path: &str, handle: &Handle<AudioSource>) {
        self.tick += 1;
        match self.entries.iter_mut().find(|entry| entry.path == path) {
            Some(entry) => {
                entry.handle = handle.clone();
                entry.used = self.tick;
            }
            None => self.entries.push(Entry { path: path.to_owned(), handle: handle.clone(), bytes: 0, used: self.tick }),
        }
    }

    /// 按已加载资源的实际字节数淘汰最久未用的句柄，直到总字节数不超过预算。
    pub fn evict(&mut self, sources: &Assets<AudioSource>) {
        for entry in &mut self.entries {
            entry.bytes = sources.get(&entry.handle).map_or(0, |source| source.bytes.len());
        }
        let mut total: usize = self.entries.iter().map(|entry| entry.bytes).sum();
        if total <= self.budget {
            return;
        }
        let mut order: Vec<usize> = (0..self.entries.len()).collect();
        order.sort_by_key(|&index| self.entries[index].used);
        let mut dropped = vec![false; self.entries.len()];
        for index in order {
            if total <= self.budget {
                break;
            }
            total -= self.entries[index].bytes;
            dropped[index] = true;
        }
        let mut kept = Vec::with_capacity(self.entries.len());
        for (index, entry) in self.entries.drain(..).enumerate() {
            if !dropped[index] {
                kept.push(entry);
            }
        }
        self.entries = kept;
    }

    /// 保活表里的资源数与字节数。
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn bytes(&self) -> usize {
        self.entries.iter().map(|entry| entry.bytes).sum()
    }

    pub fn contains(&self, path: &str) -> bool {
        self.entries.iter().any(|entry| entry.path == path)
    }
}

/// 新声源出现时把它的音频资源记进保活表，播完后资源不会立刻被卸载。
pub fn retain(
    assets: Res<AssetServer>,
    mut retained: ResMut<Retained>,
    added: Query<&AudioPlayer<AudioSource>, Added<AudioPlayer<AudioSource>>>,
) {
    for player in &added {
        if let Some(path) = assets.get_path(player.0.id()) {
            retained.hold(&path.to_string(), &player.0);
        }
    }
}

/// 按预算淘汰保活表里最久未用的句柄，并补齐已加载资源的字节数。
pub fn prune(mut retained: ResMut<Retained>, sources: Res<Assets<AudioSource>>) {
    retained.evict(&sources);
}

/// 装上保活表与它的记录、淘汰系统。
pub fn install(app: &mut App) {
    #[cfg(target_arch = "wasm32")]
    crate::worklet::install(app);
    app.init_resource::<Retained>().add_systems(Last, (retain, prune).chain());
}

/// 按增益、通道音量与淡入淡出重新平衡所有声源。数值未变时不触碰声源。
pub fn balance(
    time: &Time<Real>,
    voices: &mut Query<(&Voice, Option<&Track>, &mut AudioSink)>,
    channel_gain: impl Fn(usize) -> f32,
) {
    for (voice, track, mut sink) in voices.iter_mut() {
        let mut volume = voice.gain * channel_gain(voice.channel);
        if let Some(track) = track {
            // 循环的 AudioSink 累计播放时间，Unity 的 AudioSource.time 在每轮重置。
            let elapsed = sink.position().as_secs_f32();
            let t = if track.repeat && track.duration > 0. { elapsed % track.duration } else { elapsed };
            if track.fade_in {
                volume *= (t / 2.).clamp(0., 1.)
            }
            if track.fade_out {
                volume *= ((track.duration - t) / 2.).clamp(0., 1.)
            }
            if let Some(cut) = track.cut {
                volume *= ((cut - time.elapsed_secs_f64()) as f32 / 2.).clamp(0., 1.)
            }
        }
        if (sink.volume().to_linear() - volume).abs() > 0.00001 {
            sink.set_volume(Volume::Linear(volume))
        }
    }
}

/// 界面音效池：五个槽位轮换，同一音效半秒内不重复，提示音另有一秒冷却。
#[derive(Default)]
pub struct UiPool {
    last: Option<(u8, f64)>,
    slots: [Option<Entity>; 5],
    popup: Option<Instant>,
}

impl UiPool {
    /// 距上次提示音不足一秒时不再播放。
    pub fn accept_prompt(&mut self, shown: Instant) -> bool {
        if self.popup.is_some_and(|last| shown.saturating_duration_since(last).as_secs() < 1) {
            return false;
        }
        self.popup = Some(shown);
        true
    }

    /// 清掉已经播完的槽位。
    pub fn release(&mut self, alive: impl Fn(Entity) -> bool) {
        for slot in &mut self.slots {
            if slot.is_some_and(|id| !alive(id)) {
                *slot = None;
            }
        }
    }

    /// 半秒内同一音效不重复播放。
    pub fn duplicate(&self, id: u8, now: f64) -> bool {
        self.last.is_some_and(|(last, at)| last == id && now - at < 0.5)
    }

    /// 取一个槽位并记录本次播放，返回槽位号与该槽位上要被替换的旧声源。
    pub fn claim(&mut self, id: u8, now: f64) -> (usize, Option<Entity>) {
        let index = self.slots.iter().position(Option::is_none).unwrap_or(0);
        self.last = Some((id, now));
        (index, self.slots[index])
    }

    /// 记录槽位上的新声源。
    pub fn set(&mut self, slot: usize, voice: Entity) {
        self.slots[slot] = Some(voice);
    }
}

/// [0, 1) 上的随机数，不引入额外依赖。
pub fn random() -> f32 {
    use std::hash::BuildHasher;
    (std::collections::hash_map::RandomState::new().hash_one(0) >> 40) as f32 / 16777216.
}

/// 记录真实声源的播放进度：越过零、一百毫秒与五百毫秒时各记一次，不改变播放或设备设置。
pub fn trace(sinks: Query<(Entity, &Voice, &Name, &AudioSink)>, mut seen: Local<std::collections::HashMap<Entity, u8>>) {
    seen.retain(|id, _| sinks.contains(*id));
    for (id, voice, name, sink) in &sinks {
        let progress = sink.position().as_millis();
        let mark = if progress >= 500 {
            2
        } else if progress > 0 {
            1
        } else {
            0
        };
        if seen.get(&id) != Some(&mark) {
            seen.insert(id, mark);
            info!("原生{} 通道 {} 位置 {} ms 增益 {} 暂停 {}", name, voice.channel, progress, sink.volume().to_linear(), sink.is_paused());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn retained_keeps_recent_assets_and_evicts_the_rest_over_the_budget() {
        let mut sources = Assets::<AudioSource>::default();
        let mut retained = Retained::new(100);
        let a = sources.add(AudioSource { bytes: vec![0; 60].into() });
        retained.hold("a.ogg", &a);
        retained.evict(&sources);
        assert_eq!((retained.len(), retained.bytes()), (1, 60));

        // 再加一个就超预算：最久未用的先走。
        let b = sources.add(AudioSource { bytes: vec![0; 60].into() });
        retained.hold("b.ogg", &b);
        retained.evict(&sources);
        assert_eq!(retained.len(), 1);
        assert!(retained.contains("b.ogg") && !retained.contains("a.ogg"));

        // 再次用到 a 时它重新进表并顶掉 b。
        retained.hold("a.ogg", &a);
        retained.evict(&sources);
        assert!(retained.contains("a.ogg") && !retained.contains("b.ogg"));

        // 同一个路径只留一份句柄，字节数不重复计。
        retained.hold("a.ogg", &a);
        retained.evict(&sources);
        assert_eq!((retained.len(), retained.bytes()), (1, 60));
    }

    #[test]
    fn retained_counts_nothing_for_assets_that_have_not_loaded_yet() {
        let mut retained = Retained::new(0);
        retained.hold("未加载.ogg", &Handle::default());
        retained.evict(&Assets::default());
        assert_eq!((retained.len(), retained.bytes()), (1, 0));
    }

    #[test]
    fn popup_sound_has_a_one_second_cooldown() {
        let now = Instant::now();
        let mut pool = UiPool::default();
        assert!(pool.accept_prompt(now));
        assert!(!pool.accept_prompt(now));
        assert!(!pool.accept_prompt(now + Duration::from_millis(999)));
        assert!(pool.accept_prompt(now + Duration::from_secs(1)));
    }

    #[test]
    fn same_sound_is_not_repeated_within_half_a_second() {
        let mut pool = UiPool::default();
        assert!(!pool.duplicate(4, 10.));
        let (slot, old) = pool.claim(4, 10.);
        assert_eq!((slot, old), (0, None));
        pool.set(slot, Entity::from_raw_u32(1).unwrap());
        assert!(pool.duplicate(4, 10.4));
        assert!(!pool.duplicate(5, 10.4));
        assert!(!pool.duplicate(4, 10.6));
    }

    #[test]
    fn slots_reuse_freed_ones_and_replace_the_first_when_full() {
        let mut pool = UiPool::default();
        for (index, id) in [1u8, 2, 3, 4, 5].into_iter().enumerate() {
            let (slot, old) = pool.claim(id, index as f64);
            assert_eq!(slot, index);
            assert_eq!(old, None);
            pool.set(slot, Entity::from_raw_u32(index as u32 + 1).unwrap());
        }
        // 全部占用时替换第一个槽位。
        let (slot, old) = pool.claim(6, 5.);
        assert_eq!(slot, 0);
        assert_eq!(old, Some(Entity::from_raw_u32(1).unwrap()));
        // 播完的槽位先释放再复用。
        pool.release(|id| id != Entity::from_raw_u32(3).unwrap());
        let (slot, old) = pool.claim(7, 6.);
        assert_eq!(slot, 2);
        assert_eq!(old, None);
    }
}
