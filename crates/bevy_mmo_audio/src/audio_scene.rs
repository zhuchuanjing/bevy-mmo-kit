//! 场景音频状态机：区域音乐、场景发射器与定时 cue 排程。
//!
//! 曲目表、通道音量、地图坐标与播放适配由游戏侧给出；引擎持有排程状态与规则，
//! 不读任何游戏的资源目录，也不引用游戏的编号语义。
use crate::audio::distance_gain;
use crate::audio_play::{self, AudioSink, Track, Voice, random};
use bevy::{audio::Volume, prelude::*};
use serde::Deserialize;
use std::collections::HashMap;

/// 一块音乐区域：进入后按顺序或随机选曲，换曲前等待 `wait` 秒。
#[derive(Deserialize)]
pub struct MusicArea {
    pub name: String,
    pub random: bool,
    pub wait: f32,
    pub songs: Vec<Song>,
}

/// 区域里的一首曲目。
#[derive(Deserialize)]
pub struct Song {
    pub file: String,
    pub fade_in: bool,
    pub fade_out: bool,
}

/// 一张地图的音乐与场景配置。
#[derive(Deserialize)]
pub struct SceneMap {
    pub size: [f32; 2],
    pub areas: Vec<MusicArea>,
    pub scene: String,
}

/// 场景里的一个固定发射器。
#[derive(Deserialize)]
pub struct Emitter {
    pub file: String,
    pub pos: [f32; 3],
    pub gain: f32,
    pub speed: f32,
    pub near: f32,
    pub far: f32,
    pub linear: bool,
    #[serde(default)]
    pub curve: Vec<[f32; 4]>,
    pub repeat: bool,
    pub delay: Option<[f32; 2]>,
}

/// 一条定时 cue。播放时机、循环与距离衰减都在引擎里，筛选规则由游戏侧给出。
#[derive(Deserialize, Clone)]
pub struct Cue {
    pub file: String,
    pub start: f32,
    pub end: f32,
    pub near: f32,
    pub far: f32,
    pub repeat: bool,
}

/// 淡入淡出与按时长循环。
#[derive(Clone, Copy)]
pub struct TrackSpec {
    pub fade_in: bool,
    pub fade_out: bool,
    pub repeat: bool,
    pub duration: f32,
}

/// 一次播放请求。
pub struct Play<'a> {
    pub file: &'a str,
    pub channel: usize,
    pub gain: f32,
    pub looping: bool,
    pub speed: f32,
    /// 初始音量，缺省为 1。
    pub volume: f32,
    pub track: Option<TrackSpec>,
}

impl<'a> Play<'a> {
    /// 一次性或循环播放，音量为 1、原速、不带淡入淡出。
    pub fn plain(file: &'a str, channel: usize, gain: f32, looping: bool) -> Self {
        Self { file, channel, gain, looping, speed: 1., volume: 1., track: None }
    }
}

/// 游戏侧的播放适配：生成、停止与调整声源。
pub trait Voices {
    fn start(&mut self, play: Play<'_>) -> Entity;
    fn stop(&mut self, voice: Entity);
    /// 停掉当前所有声源。
    fn stop_all(&mut self);
    /// 声源是否还在播放。
    fn alive(&mut self, voice: Entity) -> bool;
    fn set_gain(&mut self, voice: Entity, gain: f32);
    /// 交叉淡出时音量归零的时刻。
    fn set_cut(&mut self, voice: Entity, cut: Option<f64>);
}

/// 当前所有声源的可变查询。播放设置与输出句柄一并取到，游戏侧要用它做暂停与倍速调整。
pub type LiveVoices<'q, 'qs, 'sink, 'settings, 'voice, 'track> =
    Query<'q, 'qs, (Entity, Option<&'sink mut AudioSink>, &'settings mut PlaybackSettings, &'voice mut Voice, Option<&'track mut Track>)>;

/// 场景声源的默认适配：资源目录、通道音量与新声源是否暂停由游戏侧给出，
/// 生成、停止、存活查询与增益、淡出时刻的调整都在这里。
pub struct SceneVoices<'a, 'w, 's, 'q, 'qs, 'sink, 'settings, 'voice, 'track, F: Fn(usize) -> f32> {
    pub commands: &'a mut Commands<'w, 's>,
    pub assets: &'a AssetServer,
    /// 音频资源目录。
    pub folder: &'a str,
    /// 通道音量。
    pub channel_gain: F,
    /// 新声源是否从暂停开始。
    pub off: bool,
    pub voices: &'a mut LiveVoices<'q, 'qs, 'sink, 'settings, 'voice, 'track>,
}

impl<F: Fn(usize) -> f32> Voices for SceneVoices<'_, '_, '_, '_, '_, '_, '_, '_, '_, F> {
    fn start(&mut self, play: Play<'_>) -> Entity {
        let mut settings = if play.looping { PlaybackSettings::LOOP } else { PlaybackSettings::DESPAWN }
            .with_speed(play.speed)
            .with_volume(Volume::Linear(play.volume));
        settings.paused = self.off;
        let id = audio_play::start(self.commands, self.assets, self.folder, play.file, play.channel, play.gain, (self.channel_gain)(play.channel), settings);
        if let Some(track) = play.track {
            self.commands.entity(id).insert(Track {
                fade_in: track.fade_in,
                fade_out: track.fade_out,
                repeat: track.repeat,
                duration: track.duration,
                cut: None,
            });
        }
        id
    }
    fn stop(&mut self, sound: Entity) {
        self.commands.entity(sound).try_despawn();
    }
    fn stop_all(&mut self) {
        for (entity, ..) in self.voices.iter_mut() {
            self.commands.entity(entity).try_despawn();
        }
    }
    fn alive(&mut self, sound: Entity) -> bool {
        self.voices.contains(sound)
    }
    fn set_gain(&mut self, sound: Entity, gain: f32) {
        if let Ok((_, _, _, mut playing, _)) = self.voices.get_mut(sound) {
            playing.gain = gain;
        }
    }
    fn set_cut(&mut self, sound: Entity, cut: Option<f64>) {
        if let Ok((_, _, _, _, Some(mut track))) = self.voices.get_mut(sound) {
            track.cut = cut;
        }
    }
}

/// 游戏侧的场景查询：地面高度、角色位置与可见性、曲目时长。
pub trait World {
    fn elevation(&self, position: Vec2) -> f32;
    /// 角色当前位置，不在场景里时为空。
    fn position(&self, owner: i64) -> Option<Vec2>;
    /// 角色是否仍在可见列表里。
    fn visible(&self, owner: i64) -> bool;
    fn duration(&self, file: &str) -> f32;
}

/// 角色状态声源的种类：开始、保持与结束。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PeerKind {
    /// 开始：循环时到 `end` 自行结束。
    Start,
    /// 保持：循环到状态结束。
    Hold,
    /// 结束：只播一次。
    End,
}

/// 自身状态声源的种类：状态生效期间的声源与状态结束时的声源。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GroupKind {
    Active,
    Ending,
}

#[derive(Default)]
struct Source {
    id: Option<Entity>,
    due: f64,
}

struct Effect {
    end: f64,
    due: f64,
    cue: Cue,
    position: Vec3,
    owner: i64,
}

struct PeerSound {
    owner: i64,
    group: i64,
    kind: PeerKind,
    cue: Cue,
    due: f64,
    voice: Option<Entity>,
}

/// 场景音频的排程状态。地图标识由游戏侧给出，引擎只比较它是否变化。
#[derive(Default)]
pub struct SceneAudio {
    map: Option<i64>,
    grid: Vec<u8>,
    area: Option<usize>,
    song: usize,
    tick: f64,
    next: f64,
    current: Option<(String, Entity)>,
    pending: Option<(usize, usize, f64)>,
    /// 延迟起播的开场循环曲目与它的起播时刻。
    opening: Option<(String, f64)>,
    event: Option<String>,
    sources: Vec<Source>,
    effects: Vec<Effect>,
    loops: Vec<(i64, Entity, f64)>,
    alternate: HashMap<i64, usize>,
    groups: HashMap<i64, Vec<Entity>>,
    group_cues: Vec<(f64, i64, GroupKind, Cue)>,
    peers: Vec<PeerSound>,
}

impl SceneAudio {
    pub fn map(&self) -> Option<i64> {
        self.map
    }

    /// 地图变化：停掉所有声源并重置排程。`opening` 是开场循环曲目与它的延迟秒数，
    /// 延迟为零时立即播放，否则由 `opening` 到点起播；`grid` 非空时准备区域音乐，
    /// `emitters` 是场景发射器数量。
    pub fn enter(
        &mut self,
        voices: &mut impl Voices,
        map: i64,
        grid: Option<Vec<u8>>,
        emitters: usize,
        opening: Option<(&str, f32)>,
        now: f64,
    ) {
        voices.stop_all();
        *self = Self { map: Some(map), tick: now + 1., ..default() };
        if let Some(grid) = grid {
            self.grid = grid;
        }
        self.sources.resize_with(emitters, Source::default);
        if let Some((file, delay)) = opening {
            if delay > 0. {
                self.opening = Some((file.to_owned(), now + f64::from(delay)));
            } else {
                voices.start(Play::plain(file, MUSIC, 1., true));
            }
        }
    }

    /// 开场曲目到点时开始播放。`enter` 排入的延迟开场曲目在这里起播。
    pub fn opening(&mut self, voices: &mut impl Voices, now: f64) {
        if self.opening.as_ref().is_some_and(|(_, due)| now >= *due)
            && let Some((file, _)) = self.opening.take()
        {
            voices.start(Play::plain(&file, MUSIC, 1., true));
        }
    }

    /// 区域音乐与事件音乐：每秒检查一次带音乐的角色与所在分区，换曲时交叉淡出。
    pub fn music(
        &mut self,
        voices: &mut impl Voices,
        world: &impl World,
        map: i64,
        areas: &[MusicArea],
        size: Vec2,
        hero: Vec2,
        event: Option<&str>,
        now: f64,
    ) {
        // 带音乐的角色进入可见列表时播放事件音乐，离开时结束。
        if now >= self.tick {
            if event != self.event.as_deref() {
                self.event = event.map(str::to_owned);
                self.area = None;
                self.pending = None;
                if let Some((_, id)) = self.current.take() {
                    voices.stop(id);
                }
                if let Some(file) = event {
                    let voice = voices.start(Play {
                        file,
                        channel: MUSIC,
                        gain: 1.,
                        looping: true,
                        speed: 1.,
                        volume: 0.,
                        track: Some(TrackSpec { fade_in: true, fade_out: true, repeat: true, duration: world.duration(file) }),
                    });
                    self.current = Some((file.to_owned(), voice));
                }
            }
            if event.is_some() {
                self.tick = now + 1.;
            }
        }
        let [x, z] = (hero / size * 256.).floor().as_ivec2().to_array();
        if now >= self.tick && (0..256).contains(&x) && (0..256).contains(&z) && !self.grid.is_empty() {
            self.tick = now + 1.;
            let i = self.grid[(z * 256 + x) as usize] as usize;
            let changed = self.area != Some(i);
            if let Some(area) = areas.get(i) {
                if changed {
                    info!("地图 {map} 音乐区域 {}", area.name);
                }
                let stopped = self.current.as_ref().is_none_or(|(_, id)| !voices.alive(*id));
                if stopped && self.current.is_some() && self.pending.is_none() {
                    self.current = None;
                    self.next = now + f64::from(area.wait);
                }
                if changed || (stopped && now >= self.next && self.pending.is_none()) {
                    self.pending = None;
                    if !area.songs.is_empty() {
                        let n = area.songs.len();
                        self.song = if area.random {
                            (random() * n as f32) as usize
                        } else if !changed {
                            (self.song + 1) % n
                        } else if self.song >= n {
                            0
                        } else {
                            self.song
                        };
                        let song = &area.songs[self.song];
                        let mut when = now;
                        let same = self.current.as_ref().is_some_and(|(file, _)| file == &song.file);
                        if let Some((_, id)) = &self.current
                            && !same
                            && song.fade_out
                        {
                            when += 2.;
                            voices.set_cut(*id, Some(when));
                        } else if let Some((_, id)) = &self.current {
                            voices.set_cut(*id, None);
                        }
                        if !same {
                            self.pending = Some((i, self.song, when));
                        }
                    } else if let Some((_, id)) = self.current.take() {
                        voices.stop(id);
                    }
                }
                self.area = Some(i);
            }
        }
        if let Some((i, j, when)) = self.pending
            && now >= when
        {
            self.pending = None;
            if let Some((_, id)) = self.current.take() {
                voices.stop(id);
            }
            let Some(song) = areas.get(i).and_then(|area| area.songs.get(j)) else { return };
            if !song.file.is_empty() {
                // 首次创建声源时还没有 AudioSink，播放请求必须带上初始音量。
                let voice = voices.start(Play {
                    file: &song.file,
                    channel: MUSIC,
                    gain: 1.,
                    looping: false,
                    speed: 1.,
                    volume: if song.fade_in { 0. } else { 1. },
                    track: Some(TrackSpec {
                        fade_in: song.fade_in,
                        fade_out: song.fade_out,
                        repeat: false,
                        duration: world.duration(&song.file),
                    }),
                });
                self.current = Some((song.file.clone(), voice));
            }
        }
    }

    /// 场景发射器：按距离增益启停，离开范围后按延迟或一次性规则重排。
    pub fn emitters(&mut self, voices: &mut impl Voices, emitters: &[Emitter], listener: Vec3, now: f64) {
        for (emitter, status) in emitters.iter().zip(&mut self.sources) {
            let [x, y, z] = emitter.pos;
            let d = Vec3::new(x, y, -z).distance(listener);
            let gain = emitter.gain * distance_gain(d, emitter.near, emitter.far, emitter.linear, &emitter.curve);
            if let Some(id) = status.id {
                if voices.alive(id) {
                    if gain > 0. {
                        voices.set_gain(id, gain);
                        continue;
                    }
                    voices.stop(id);
                } else if let Some([min, max]) = emitter.delay {
                    status.due = now + f64::from(min + (max - min) * random());
                } else if !emitter.repeat {
                    status.due = f64::INFINITY;
                }
                status.id = None;
            }
            if gain > 0. && now >= status.due {
                status.id = Some(voices.start(Play {
                    file: &emitter.file,
                    channel: AMBIENT,
                    gain,
                    looping: emitter.repeat,
                    speed: emitter.speed,
                    volume: 1.,
                    track: None,
                }));
            }
        }
    }

    /// 清掉所有角色状态声源。
    pub fn peer_clear(&mut self, voices: &mut impl Voices) {
        for sound in self.peers.drain(..) {
            if let Some(voice) = sound.voice {
                voices.stop(voice);
            }
        }
    }

    /// 角色离开可见列表：停掉它的状态声源。
    pub fn peer_leave(&mut self, voices: &mut impl Voices, owner: i64) {
        self.peers.retain(|sound| {
            let stop = sound.owner == owner;
            if stop && let Some(voice) = sound.voice {
                voices.stop(voice);
            }
            !stop
        });
    }

    /// 角色的某个状态结束：停掉它的保持声源。
    pub fn peer_removed(&mut self, voices: &mut impl Voices, owner: i64, group: i64) {
        self.peers.retain(|sound| {
            let stop = (sound.owner, sound.group) == (owner, group) && sound.kind == PeerKind::Hold;
            if stop && let Some(voice) = sound.voice {
                voices.stop(voice);
            }
            !stop
        });
    }

    /// 排入一条角色状态声源。
    pub fn peer_push(&mut self, owner: i64, group: i64, kind: PeerKind, cue: Cue, now: f64) {
        let due = now + f64::from(cue.start);
        self.peers.push(PeerSound { owner, group, kind, cue, due, voice: None });
    }

    /// 推进角色状态声源：位置消失或超时即停，到点按距离增益播放或更新。
    pub fn peers(&mut self, voices: &mut impl Voices, world: &impl World, listener: Vec3, now: f64) {
        self.peers.retain_mut(|sound| {
            let cue = &sound.cue;
            let looping = cue.repeat && sound.kind != PeerKind::End;
            let timed_out = sound.kind == PeerKind::Start && looping && now >= sound.due + f64::from((cue.end - cue.start).max(0.));
            let Some(point) = world.position(sound.owner).filter(|_| !timed_out) else {
                if let Some(voice) = sound.voice {
                    voices.stop(voice);
                }
                return false;
            };
            if now < sound.due {
                return true;
            }
            let gain = distance_gain(listener.distance(Vec3::new(point.x, world.elevation(point), -point.y)), cue.near, cue.far, true, &[]);
            if let Some(voice) = sound.voice {
                if !voices.alive(voice) {
                    return false;
                }
                voices.set_gain(voice, gain);
                return true;
            }
            if gain <= 0. {
                return looping;
            }
            sound.voice = Some(voices.start(Play::plain(&cue.file, EFFECT, gain, looping)));
            true
        });
    }

    /// 自身状态的开关：生效时排入生效声源，结束时停掉循环声源并排入结束声源。
    /// `cues` 是本次变化要排入的声源，状态未变时忽略。
    pub fn group<I: IntoIterator<Item = (GroupKind, Cue)>>(&mut self, voices: &mut impl Voices, group: i64, active: bool, cues: I, now: f64) {
        if active == self.groups.contains_key(&group) {
            return;
        }
        if active {
            self.groups.insert(group, Vec::new());
        } else if let Some(ids) = self.groups.remove(&group) {
            for id in ids {
                voices.stop(id);
            }
        }
        for (kind, cue) in cues {
            let due = now + f64::from(cue.start);
            self.group_cues.push((due, group, kind, cue));
        }
    }

    /// 推进自身状态声源：状态翻转后丢弃过期的排程，到点按主角距离播放。
    pub fn groups(&mut self, voices: &mut impl Voices, world: &impl World, listener: Vec3, hero: Vec2, now: f64) {
        self.group_cues.retain(|(due, group, kind, cue)| {
            if (*kind == GroupKind::Ending) == self.groups.contains_key(group) {
                return false;
            }
            if *due > now {
                return true;
            }
            let looping = cue.repeat && *kind != GroupKind::Ending;
            let gain = distance_gain(listener.distance(Vec3::new(hero.x, world.elevation(hero), -hero.y)), cue.near, cue.far, true, &[]);
            let voice = voices.start(Play::plain(&cue.file, EFFECT, gain, looping));
            if looping && let Some(ids) = self.groups.get_mut(group) {
                ids.push(voice);
            }
            false
        });
    }

    /// 停掉某角色之前的循环声源；`keep_one_shot` 时保留它未播放的一次性声源。
    pub fn actor_stop(&mut self, voices: &mut impl Voices, actor: i64, keep_one_shot: bool) {
        self.loops.retain(|&(owner, id, _)| {
            if owner == actor {
                voices.stop(id);
            }
            owner != actor
        });
        self.effects.retain(|e| e.owner != actor || (!e.cue.repeat && keep_one_shot));
    }

    /// 角色动作的轮换序号，`advance` 时加一。
    pub fn alternate(&mut self, actor: i64, advance: bool) -> usize {
        let index = self.alternate.entry(actor).or_default();
        if advance {
            *index += 1;
        }
        *index
    }

    /// 排入一条动作声源。
    pub fn effect(&mut self, owner: i64, position: Vec3, cue: Cue, now: f64) {
        let (due, end) = (now + f64::from(cue.start), now + f64::from(cue.end));
        self.effects.push(Effect { end, due, cue, position, owner });
    }

    /// 推进动作声源：到点按距离增益播放，循环声源记入循环表。
    pub fn effects(&mut self, voices: &mut impl Voices, world: &impl World, listener: Vec3, now: f64) {
        self.effects.retain(|e| {
            if now < e.due {
                return true;
            }
            if !world.visible(e.owner) {
                return false;
            }
            let gain = distance_gain(listener.distance(e.position), e.cue.near, e.cue.far, true, &[]);
            if gain > 0. {
                let voice = voices.start(Play::plain(&e.cue.file, EFFECT, gain, e.cue.repeat));
                if e.cue.repeat {
                    self.loops.push((e.owner, voice, e.end));
                }
            }
            false
        });
    }

    /// 清理循环声源：到时或角色离开可见列表即停。
    pub fn loops(&mut self, voices: &mut impl Voices, world: &impl World, now: f64) {
        self.loops.retain(|&(owner, id, end)| {
            if now >= end || !world.visible(owner) {
                voices.stop(id);
                return false;
            }
            true
        });
    }
}

/// 通道编号：音乐、场景与效果。游戏侧的通道音量按这些编号给出。
pub const MUSIC: usize = 1;
pub const AMBIENT: usize = 2;
pub const EFFECT: usize = 3;

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Fake {
        started: Vec<(String, usize, f32, bool, f32)>,
        stopped: Vec<Entity>,
        gains: Vec<(Entity, f32)>,
        cuts: Vec<(Entity, Option<f64>)>,
        gone: Vec<Entity>,
    }

    impl Voices for Fake {
        fn start(&mut self, play: Play<'_>) -> Entity {
            self.started.push((play.file.to_owned(), play.channel, play.gain, play.looping, play.volume));
            Entity::from_raw_u32(self.started.len() as u32).unwrap()
        }
        fn stop(&mut self, voice: Entity) {
            self.stopped.push(voice);
            self.gone.push(voice);
        }
        fn stop_all(&mut self) {
            self.gone.clear();
        }
        fn alive(&mut self, voice: Entity) -> bool {
            !self.gone.contains(&voice)
        }
        fn set_gain(&mut self, voice: Entity, gain: f32) {
            self.gains.push((voice, gain));
        }
        fn set_cut(&mut self, voice: Entity, cut: Option<f64>) {
            self.cuts.push((voice, cut));
        }
    }

    impl Fake {
        /// 声源自行播完。
        fn kill(&mut self, voice: Entity) {
            self.gone.push(voice);
        }
    }

    struct Flat {
        owners: HashMap<i64, Vec2>,
        visible: Vec<i64>,
    }

    impl World for Flat {
        fn elevation(&self, _: Vec2) -> f32 {
            0.
        }
        fn position(&self, owner: i64) -> Option<Vec2> {
            self.owners.get(&owner).copied()
        }
        fn visible(&self, owner: i64) -> bool {
            self.visible.contains(&owner)
        }
        fn duration(&self, _: &str) -> f32 {
            10.
        }
    }

    fn cue(file: &str, start: f32, end: f32, repeat: bool) -> Cue {
        Cue { file: file.into(), start, end, near: 1., far: 100., repeat }
    }

    fn song(file: &str, fade_in: bool, fade_out: bool) -> Song {
        Song { file: file.into(), fade_in, fade_out }
    }

    fn area(name: &str, random: bool, songs: Vec<Song>) -> MusicArea {
        MusicArea { name: name.into(), random, wait: 2., songs }
    }

    #[test]
    fn enter_stops_everything_and_plays_the_login_loop() {
        let mut state = SceneAudio::default();
        let mut voices = Fake::default();
        state.enter(&mut voices, 0, None, 0, Some(("login.ogg", 0.)), 5.);
        assert_eq!(state.map(), Some(0));
        assert_eq!(voices.started, [("login.ogg".to_owned(), MUSIC, 1., true, 1.)]);
    }

    #[test]
    fn opening_track_waits_out_its_delay_and_prepares_emitters_without_a_grid() {
        let mut state = SceneAudio::default();
        let mut voices = Fake::default();
        state.enter(&mut voices, 1, None, 2, Some(("map.ogg", 5.)), 10.);
        assert!(voices.started.is_empty(), "延迟未到不播放");
        state.opening(&mut voices, 14.9);
        assert!(voices.started.is_empty());
        state.opening(&mut voices, 15.);
        assert_eq!(voices.started, [("map.ogg".to_owned(), MUSIC, 1., true, 1.)]);
        // 到点后只起播一次。
        state.opening(&mut voices, 20.);
        assert_eq!(voices.started.len(), 1);

        // 没有区域网格时发射器照常按距离启停。
        let emitters = [
            Emitter { file: "bird.ogg".into(), pos: [0., 0., 0.], gain: 1., speed: 1., near: 0., far: 10., linear: true, curve: vec![], repeat: true, delay: None },
            Emitter { file: "wind.ogg".into(), pos: [100., 0., 0.], gain: 1., speed: 1., near: 0., far: 10., linear: true, curve: vec![], repeat: true, delay: None },
        ];
        state.emitters(&mut voices, &emitters, Vec3::ZERO, 20.);
        assert_eq!(voices.started.len(), 2);
        assert_eq!(voices.started[1].0, "bird.ogg");
    }

    #[test]
    fn area_music_follows_the_grid_and_cross_fades_on_change() {
        let mut state = SceneAudio::default();
        let mut voices = Fake::default();
        let mut grid = vec![0u8; 256 * 256];
        grid[0] = 1;
        state.enter(&mut voices, 7, Some(grid), 0, None, 0.);
        let world = Flat { owners: HashMap::new(), visible: vec![] };
        let areas = [
            area("城区", false, vec![song("a.ogg", false, false), song("b.ogg", false, false)]),
            area("郊外", false, vec![song("c.ogg", false, true)]),
        ];
        let size = Vec2::splat(256.);
        let first = Entity::from_raw_u32(1).unwrap();

        // 进图第一秒不检查分区，之后进入城区并播放第一首。
        state.music(&mut voices, &world, 7, &areas, size, Vec2::new(1., 1.), None, 0.5);
        assert!(voices.started.is_empty());
        state.music(&mut voices, &world, 7, &areas, size, Vec2::new(1., 1.), None, 1.5);
        assert_eq!(voices.started.len(), 1);
        assert_eq!(voices.started[0].0, "a.ogg");
        // 同一分区、同一秒内不重复检查，也不换曲。
        state.music(&mut voices, &world, 7, &areas, size, Vec2::new(1., 1.), None, 2.5);
        assert_eq!(voices.started.len(), 1);
        // 换区：旧曲交叉淡出，两秒后才换曲。
        state.music(&mut voices, &world, 7, &areas, size, Vec2::ZERO, None, 3.5);
        assert_eq!(voices.cuts.last(), Some(&(first, Some(3.5 + 2.))));
        assert_eq!(voices.started.len(), 1, "淡出期间不换曲");
        state.music(&mut voices, &world, 7, &areas, size, Vec2::ZERO, None, 5.6);
        assert_eq!(voices.started.last().map(|s| s.0.clone()), Some("c.ogg".to_owned()));
        assert_eq!(voices.stopped, [first]);
    }

    #[test]
    fn area_music_advances_to_the_next_song_when_the_current_one_ends() {
        let mut state = SceneAudio::default();
        let mut voices = Fake::default();
        state.enter(&mut voices, 7, Some(vec![0u8; 256 * 256]), 0, None, 0.);
        let world = Flat { owners: HashMap::new(), visible: vec![] };
        let areas = [area("城区", false, vec![song("a.ogg", false, false), song("b.ogg", false, false)])];
        let size = Vec2::splat(256.);
        state.music(&mut voices, &world, 7, &areas, size, Vec2::ZERO, None, 1.5);
        assert_eq!(voices.started[0].0, "a.ogg");
        // 当前曲目播完：先等区域的间隔，间隔内不换曲。
        voices.kill(Entity::from_raw_u32(1).unwrap());
        state.music(&mut voices, &world, 7, &areas, size, Vec2::ZERO, None, 2.5);
        assert_eq!(voices.started.len(), 1);
        state.music(&mut voices, &world, 7, &areas, size, Vec2::ZERO, None, 4.6);
        assert_eq!(voices.started.last().map(|s| s.0.clone()), Some("b.ogg".to_owned()));
    }

    #[test]
    fn emitter_starts_in_range_and_stops_out_of_range() {
        let mut state = SceneAudio::default();
        let mut voices = Fake::default();
        state.enter(&mut voices, 1, Some(vec![0; 256 * 256]), 1, None, 0.);
        let emitters = [Emitter {
            file: "bird.ogg".into(),
            pos: [10., 0., 10.],
            gain: 1.,
            speed: 1.,
            near: 1.,
            far: 20.,
            linear: true,
            curve: Vec::new(),
            repeat: true,
            delay: None,
        }];
        state.emitters(&mut voices, &emitters, Vec3::new(10., 0., -10.), 1.);
        assert_eq!(voices.started.len(), 1);
        // 仍在范围内只更新增益。
        state.emitters(&mut voices, &emitters, Vec3::new(12., 0., -10.), 1.1);
        assert_eq!(voices.started.len(), 1);
        assert_eq!(voices.gains.len(), 1);
        // 离开范围后停掉循环声源。
        state.emitters(&mut voices, &emitters, Vec3::new(500., 0., -500.), 1.2);
        assert_eq!(voices.stopped, [Entity::from_raw_u32(1).unwrap()]);
    }

    #[test]
    fn effect_plays_at_its_start_and_loops_until_its_end() {
        let mut state = SceneAudio::default();
        let mut voices = Fake::default();
        let world = Flat { owners: HashMap::new(), visible: vec![7] };
        state.effect(7, Vec3::ZERO, cue("hit.ogg", 0.5, 2., true), 10.);
        state.effects(&mut voices, &world, Vec3::ZERO, 10.2);
        assert!(voices.started.is_empty(), "未到开始时间不播放");
        state.effects(&mut voices, &world, Vec3::ZERO, 10.6);
        assert_eq!(voices.started.len(), 1);
        // 循环声源到时后停掉。
        state.loops(&mut voices, &world, 12.);
        assert_eq!(voices.stopped, [Entity::from_raw_u32(1).unwrap()]);
        // 角色离开可见列表后不再播放。
        let hidden = Flat { owners: HashMap::new(), visible: vec![] };
        state.effect(7, Vec3::ZERO, cue("hit.ogg", 0., 1., false), 20.);
        state.effects(&mut voices, &hidden, Vec3::ZERO, 20.);
        assert_eq!(voices.started.len(), 1);
    }

    #[test]
    fn actor_stop_drops_loops_and_keeps_one_shot_effects_when_asked() {
        let mut state = SceneAudio::default();
        let mut voices = Fake::default();
        let world = Flat { owners: HashMap::new(), visible: vec![7] };
        state.effect(7, Vec3::ZERO, cue("loop.ogg", 0., 5., true), 0.);
        state.effect(7, Vec3::ZERO, cue("once.ogg", 3., 4., false), 0.);
        state.effects(&mut voices, &world, Vec3::ZERO, 0.1);
        state.actor_stop(&mut voices, 7, true);
        assert_eq!(voices.stopped, [Entity::from_raw_u32(1).unwrap()]);
        // 保留的一次性声源仍会播放。
        state.effects(&mut voices, &world, Vec3::ZERO, 3.5);
        assert_eq!(voices.started.last().map(|s| s.0.clone()), Some("once.ogg".to_owned()));
        // 轮换序号按角色累计。
        assert_eq!(state.alternate(7, false), 0);
        assert_eq!(state.alternate(7, true), 1);
        assert_eq!(state.alternate(7, true), 2);
    }

    #[test]
    fn group_cues_follow_the_state_and_stop_loops_when_it_ends() {
        let mut state = SceneAudio::default();
        let mut voices = Fake::default();
        let world = Flat { owners: HashMap::new(), visible: vec![] };
        let start = cue("on.ogg", 0., 1., false);
        let hold = cue("hold.ogg", 0., 1., true);
        let end = cue("off.ogg", 0., 1., false);
        state.group(&mut voices, 161, true, [(GroupKind::Active, start.clone()), (GroupKind::Active, hold.clone())], 0.);
        // 状态未变时忽略重复的开关。
        state.group(&mut voices, 161, true, [(GroupKind::Active, start.clone())], 0.);
        state.groups(&mut voices, &world, Vec3::ZERO, Vec2::ZERO, 0.1);
        assert_eq!(voices.started.len(), 2);
        state.group(&mut voices, 161, false, [(GroupKind::Ending, end.clone())], 1.);
        // 循环声源随状态结束停掉。
        assert_eq!(voices.stopped, [Entity::from_raw_u32(2).unwrap()]);
        state.groups(&mut voices, &world, Vec3::ZERO, Vec2::ZERO, 1.1);
        assert_eq!(voices.started.last().map(|s| s.0.clone()), Some("off.ogg".to_owned()));
    }

    #[test]
    fn peer_sounds_follow_position_kind_and_removal() {
        let mut state = SceneAudio::default();
        let mut voices = Fake::default();
        let mut world = Flat { owners: HashMap::from([(9, Vec2::new(3., 4.))]), visible: vec![9] };
        let hold = cue("hold.ogg", 0., 1., true);
        let start = cue("start.ogg", 0., 1., true);
        state.peer_push(9, 161, PeerKind::Hold, hold.clone(), 0.);
        state.peer_push(9, 161, PeerKind::Start, start.clone(), 0.);
        state.peers(&mut voices, &world, Vec3::ZERO, 0.1);
        assert_eq!(voices.started.len(), 2);
        // 开始声源到时后自行结束，保持声源继续。
        state.peers(&mut voices, &world, Vec3::ZERO, 2.);
        assert!(voices.stopped.contains(&Entity::from_raw_u32(2).unwrap()));
        // 状态结束停掉保持声源。
        state.peer_removed(&mut voices, 9, 161);
        assert!(voices.stopped.contains(&Entity::from_raw_u32(1).unwrap()));
        // 角色离开后位置消失，剩余声源停掉。
        state.peer_push(9, 161, PeerKind::Hold, hold.clone(), 5.);
        world.owners.clear();
        state.peers(&mut voices, &world, Vec3::ZERO, 5.1);
        assert!(state.peers.is_empty());
    }
}
