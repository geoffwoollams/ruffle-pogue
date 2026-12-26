//! A page's sound. What is played is mixed in a thread of the program's own (`Mixer::mix`); the page's objects, which stay in
//! theirs, hear from `ended` that something is over.

use crate::page::EventTarget;
use js_sys::{ArrayBuffer, Function, Promise};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::Cursor;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::task::Waker;
use wasm_bindgen::{Absent, JsValue, class};

class!(AudioNode: EventTarget, "EventTarget", "Object");
class!(AudioContext: EventTarget, "EventTarget", "Object");
class!(OfflineAudioContext: EventTarget, "EventTarget", "Object");
class!(AudioBuffer: js_sys::Object, "Object");
class!(AudioBufferSourceNode: AudioNode, "AudioNode", "EventTarget", "Object");
class!(GainNode: AudioNode, "AudioNode", "EventTarget", "Object");
class!(StereoPannerNode: AudioNode, "AudioNode", "EventTarget", "Object");
class!(AudioDestinationNode: AudioNode, "AudioNode", "EventTarget", "Object");
class!(AudioParam: js_sys::Object, "Object");
class!(HtmlAudioElement: js_sys::Object, "Object");

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AudioContextState {
    Suspended,
    Running,
    Closed,
}

pub const RATE: u32 = 44100;
/// Of one sound: ten minutes
const MOST_FRAMES: usize = RATE as usize * 600;
/// At once: more than any movie's channels, with all that is just ending
const MOST_VOICES: usize = 256;

struct Voice {
    channels: Arc<Vec<Vec<f32>>>,
    /// In frames, and how many of them for each that is played
    at: f64,
    step: f64,
    /// Where it is over, if not at its own end
    end: f64,
    /// From where to where it is repeated
    again: Option<(f64, f64)>,
    gains: Vec<Arc<AtomicU32>>,
    pans: Vec<Arc<AtomicU32>>,
}

#[derive(Default)]
pub struct Mixer {
    voices: HashMap<u64, Voice>,
    over: Vec<u64>,
    /// Told when there is one more of those
    waker: Option<Waker>,
    next: u64,
    frames: u64,
    suspended: bool,
}

fn number(param: &AtomicU32) -> f32 {
    f32::from_bits(param.load(Relaxed))
}

impl Mixer {
    /// Adds what is playing to a buffer of two channels
    pub fn mix(&mut self, out: &mut [f32]) {
        if self.suspended {
            return;
        }
        self.frames += out.len() as u64 / 2;
        let over = &mut self.over;
        self.voices.retain(|id, voice| {
            let going = voice.mix(out);
            if !going {
                over.push(*id);
            }
            going
        });
        self.tell();
    }

    fn tell(&self) {
        if let Some(waker) = self.waker.as_ref().filter(|_| !self.over.is_empty()) {
            waker.wake_by_ref();
        }
    }
}

impl Voice {
    fn mix(&mut self, out: &mut [f32]) -> bool {
        let (left, right) = (&self.channels[0], self.channels.get(1).unwrap_or(&self.channels[0]));
        let length = left.len().min(right.len()) as f64;
        let length = length.min(self.end);
        let gain: f32 = self.gains.iter().map(|g| number(g).clamp(0.0, 4.0)).product();
        let pan = self.pans.iter().map(|p| number(p)).sum::<f32>().clamp(-1.0, 1.0);
        let two = self.channels.len() > 1;
        let (turn_left, turn_right) = (((1.0 + pan) * std::f32::consts::FRAC_PI_4).cos(), ((1.0 + pan) * std::f32::consts::FRAC_PI_4).sin());
        // As in the Web Audio API: one channel is turned between the two sides, of two one gives way to the other
        let (left_gain, right_gain) = match (two, pan) {
            (false, _) if self.pans.is_empty() => (gain, gain),
            (false, _) => (gain * turn_left, gain * turn_right),
            (true, pan) => (gain * (1.0 - pan.max(0.0)), gain * (1.0 + pan.min(0.0))),
        };
        for frame in out.chunks_exact_mut(2) {
            if let Some((from, to)) = self.again
                && self.at >= to
            {
                self.at = from + (self.at - to) % (to - from);
            }
            if self.at >= length {
                return false;
            }
            let (whole, part) = (self.at as usize, self.at.fract() as f32);
            let value = |samples: &[f32]| {
                let (a, b) = (samples[whole], samples.get(whole + 1).copied().unwrap_or(0.0));
                a + (b - a) * part
            };
            frame[0] += value(left) * left_gain;
            frame[1] += value(right) * right_gain;
            self.at += self.step;
        }
        true
    }
}

struct Playing {
    id: u64,
    node: AudioBufferSourceNode,
}

thread_local! {
    static MIXER: Arc<Mutex<Mixer>> = Arc::default();
    static CONTEXT: AudioContext = AudioContext::make(());
    static PLAYING: RefCell<Vec<Playing>> = RefCell::default();
}

/// For the program: what mixes this page's sound
pub fn mixer() -> Arc<Mutex<Mixer>> {
    MIXER.with(Arc::clone)
}

fn with_mixer<T>(work: impl FnOnce(&mut Mixer) -> T) -> T {
    MIXER.with(|mixer| work(&mut mixer.lock().unwrap_or_else(|e| e.into_inner())))
}

/// For the program: who is told that something is over, and that it is time for `ended`
pub fn set_waker(waker: Waker) {
    with_mixer(|mixer| mixer.waker = Some(waker));
}

/// For the program, in every turn: tells the page what is over
pub fn ended() {
    let over = with_mixer(|mixer| std::mem::take(&mut mixer.over));
    if over.is_empty() {
        return;
    }
    let nodes: Vec<_> = PLAYING.with(|playing| playing.borrow_mut().extract_if(.., |p| over.contains(&p.id)).collect());
    for Playing { node, .. } in nodes {
        js_sys::run(&node.property("on ended"), &[]);
    }
}

impl Absent for AudioContext {
    /// (a page's function that gives the one context it has)
    fn absent(_: &str) -> Self {
        CONTEXT.with(Clone::clone)
    }
}

#[derive(Default)]
struct Node {
    to: RefCell<Option<AudioNode>>,
    gain: Option<AudioParam>,
    pan: Option<AudioParam>,
}

struct Source {
    node: Node,
    buffer: RefCell<Option<AudioBuffer>>,
    again: Cell<bool>,
    from: Cell<f64>,
    to: Cell<f64>,
    voice: Cell<Option<u64>>,
    /// Of an OfflineAudioContext, which only makes it another rate
    offline: bool,
}

struct Buffer {
    rate: f32,
    channels: RefCell<Vec<Vec<f32>>>,
    ready: RefCell<Option<Arc<Vec<Vec<f32>>>>>,
}

impl AudioParam {
    fn of(value: f32) -> Self {
        Self::make(Arc::new(AtomicU32::new(value.to_bits())))
    }
    fn shared(&self) -> Arc<AtomicU32> {
        self.native::<Arc<AtomicU32>>().cloned().unwrap_or_default()
    }
    pub fn value(&self) -> f32 {
        number(&self.shared())
    }
    pub fn set_value(&self, value: f32) {
        self.shared().store(if value.is_finite() { value } else { 0.0 }.to_bits(), Relaxed);
    }
}

impl AudioNode {
    fn node(&self) -> Option<&Node> {
        self.native::<Node>().or_else(|| self.native::<Source>().map(|s| &s.node))
    }
    pub fn connect_with_audio_node(&self, to: &AudioNode) -> Result<AudioNode, JsValue> {
        if let Some(node) = self.node() {
            *node.to.borrow_mut() = Some(to.clone());
        }
        Ok(to.clone())
    }
    pub fn disconnect(&self) -> Result<(), JsValue> {
        if let Some(node) = self.node() {
            *node.to.borrow_mut() = None;
        }
        Ok(())
    }
}

impl GainNode {
    pub fn new(_: &AudioContext) -> Result<Self, JsValue> {
        Ok(Self::make(Node { gain: Some(AudioParam::of(1.0)), ..Node::default() }))
    }
    pub fn gain(&self) -> AudioParam {
        self.node().and_then(|n| n.gain.clone()).unwrap_or_else(|| AudioParam::of(1.0))
    }
}
impl StereoPannerNode {
    pub fn new(_: &AudioContext) -> Result<Self, JsValue> {
        Ok(Self::make(Node { pan: Some(AudioParam::of(0.0)), ..Node::default() }))
    }
    pub fn pan(&self) -> AudioParam {
        self.node().and_then(|n| n.pan.clone()).unwrap_or_else(|| AudioParam::of(0.0))
    }
}

impl AudioBufferSourceNode {
    fn blank(offline: bool) -> Self {
        Self::make(Source {
            node: Node::default(),
            buffer: RefCell::default(),
            again: Cell::new(false),
            from: Cell::new(0.0),
            to: Cell::new(0.0),
            voice: Cell::new(None),
            offline,
        })
    }
    fn source(&self) -> &Source {
        self.native().expect("made as one")
    }
    pub fn new(_: &AudioContext) -> Result<Self, JsValue> {
        Ok(Self::blank(false))
    }
    pub fn set_buffer(&self, buffer: Option<&AudioBuffer>) {
        *self.source().buffer.borrow_mut() = buffer.cloned();
    }
    pub fn buffer(&self) -> Option<AudioBuffer> {
        self.source().buffer.borrow().clone()
    }
    pub fn set_loop(&self, on: bool) {
        self.source().again.set(on);
        let again = self.again();
        if let Some(id) = self.source().voice.get() {
            with_mixer(|mixer| mixer.voices.get_mut(&id).into_iter().for_each(|v| v.again = again));
        }
    }
    pub fn set_loop_start(&self, seconds: f64) {
        self.source().from.set(seconds);
    }
    pub fn set_loop_end(&self, seconds: f64) {
        self.source().to.set(seconds);
    }
    fn again(&self) -> Option<(f64, f64)> {
        let source = self.source();
        let buffer = source.buffer.borrow();
        let buffer = buffer.as_ref().filter(|_| source.again.get())?;
        let (rate, length) = (buffer.sample_rate() as f64, buffer.length() as f64);
        let (from, to) = (source.from.get() * rate, source.to.get() * rate);
        let (from, to) = if to > from && from >= 0.0 { (from, to.min(length)) } else { (0.0, length) };
        (to - from >= 1.0).then_some((from, to))
    }
    pub fn start(&self) -> Result<(), JsValue> {
        self.start_with_when_and_grain_offset(0.0, 0.0)
    }
    pub fn start_with_when_and_grain_offset(&self, when: f64, offset: f64) -> Result<(), JsValue> {
        self.start_with_when_and_grain_offset_and_grain_duration(when, offset, f64::INFINITY)
    }
    pub fn start_with_when_and_grain_offset_and_grain_duration(&self, _: f64, offset: f64, duration: f64) -> Result<(), JsValue> {
        let source = self.source();
        let buffer = source.buffer.borrow().clone();
        let Some(buffer) = buffer.filter(|_| !source.offline) else { return Ok(()) };
        if source.voice.get().is_some() {
            return Err("it has been started".into());
        }
        let (mut gains, mut pans) = (vec![], vec![]);
        let mut at = source.node.to.borrow().clone();
        for _ in 0..8 {
            let Some(node) = at.take() else { break };
            if let Some(node) = node.node() {
                gains.extend(node.gain.as_ref().map(AudioParam::shared));
                pans.extend(node.pan.as_ref().map(AudioParam::shared));
                at = node.to.borrow().clone();
            }
        }
        let rate = buffer.sample_rate() as f64;
        let again = self.again();
        let voice = Voice { channels: buffer.ready(), at: offset.max(0.0) * rate, end: (offset.max(0.0) + duration.max(0.0)) * rate, step: rate / RATE as f64, again, gains, pans };
        let id = with_mixer(|mixer| {
            if mixer.voices.len() >= MOST_VOICES || voice.channels.is_empty() {
                return None;
            }
            mixer.next += 1;
            mixer.voices.insert(mixer.next, voice);
            Some(mixer.next)
        });
        let Some(id) = id else { return Err("too much is playing".into()) };
        source.voice.set(Some(id));
        PLAYING.with(|playing| playing.borrow_mut().push(Playing { id, node: self.clone() }));
        Ok(())
    }
    pub fn stop(&self) -> Result<(), JsValue> {
        self.stop_with_when(0.0)
    }
    pub fn stop_with_when(&self, _: f64) -> Result<(), JsValue> {
        if let Some(id) = self.source().voice.get() {
            with_mixer(|mixer| {
                if mixer.voices.remove(&id).is_some() {
                    mixer.over.push(id);
                    mixer.tell();
                }
            });
        }
        Ok(())
    }
}

impl AudioBuffer {
    fn of(rate: f32, channels: Vec<Vec<f32>>) -> Self {
        Self::make(Buffer { rate, channels: RefCell::new(channels), ready: RefCell::default() })
    }
    fn inner(&self) -> &Buffer {
        self.native().expect("made as one")
    }
    fn ready(&self) -> Arc<Vec<Vec<f32>>> {
        let inner = self.inner();
        inner.ready.borrow_mut().get_or_insert_with(|| Arc::new(inner.channels.borrow().clone())).clone()
    }
    pub fn sample_rate(&self) -> f32 {
        self.inner().rate
    }
    pub fn length(&self) -> u32 {
        self.inner().channels.borrow().first().map_or(0, |c| c.len() as u32)
    }
    pub fn number_of_channels(&self) -> u32 {
        self.inner().channels.borrow().len() as u32
    }
    pub fn duration(&self) -> f64 {
        self.length() as f64 / self.sample_rate() as f64
    }
    pub fn get_channel_data(&self, channel: u32) -> Result<Vec<f32>, JsValue> {
        self.inner().channels.borrow().get(channel as usize).cloned().ok_or_else(|| "no such channel".into())
    }
    pub fn copy_to_channel(&self, from: &[f32], channel: i32) -> Result<(), JsValue> {
        let inner = self.inner();
        let mut channels = inner.channels.borrow_mut();
        let Some(to) = channels.get_mut(channel as usize) else { return Err("no such channel".into()) };
        let length = from.len().min(to.len());
        to[..length].copy_from_slice(&from[..length]);
        *inner.ready.borrow_mut() = None;
        Ok(())
    }
}

fn blank_buffer(channels: u32, frames: u32, rate: f32) -> Result<AudioBuffer, JsValue> {
    if !(1..=32).contains(&channels) || frames == 0 || frames as usize > MOST_FRAMES || !(1000.0..=384_000.0).contains(&rate) {
        return Err("no such sound can be".into());
    }
    Ok(AudioBuffer::of(rate, vec![vec![0.0; frames as usize]; channels as usize]))
}

impl AudioContext {
    pub fn new() -> Result<Self, JsValue> {
        Ok(Self::absent(""))
    }
    pub fn current_time(&self) -> f64 {
        with_mixer(|mixer| mixer.frames as f64 / RATE as f64)
    }
    pub fn sample_rate(&self) -> f32 {
        RATE as f32
    }
    pub fn state(&self) -> AudioContextState {
        if with_mixer(|mixer| mixer.suspended) { AudioContextState::Suspended } else { AudioContextState::Running }
    }
    fn suspended(&self, on: bool) -> Result<Promise, JsValue> {
        with_mixer(|mixer| mixer.suspended = on);
        Ok(Promise::resolve(&JsValue::UNDEFINED))
    }
    pub fn resume(&self) -> Result<Promise, JsValue> {
        self.suspended(false)
    }
    pub fn suspend(&self) -> Result<Promise, JsValue> {
        self.suspended(true)
    }
    pub fn destination(&self) -> AudioDestinationNode {
        AudioDestinationNode::make(Node::default())
    }
    pub fn create_buffer(&self, channels: u32, frames: u32, rate: f32) -> Result<AudioBuffer, JsValue> {
        blank_buffer(channels, frames, rate)
    }
    pub fn create_buffer_source(&self) -> Result<AudioBufferSourceNode, JsValue> {
        AudioBufferSourceNode::new(self)
    }
    pub fn create_gain(&self) -> Result<GainNode, JsValue> {
        GainNode::new(self)
    }
    pub fn create_stereo_panner(&self) -> Result<StereoPannerNode, JsValue> {
        StereoPannerNode::new(self)
    }
    pub fn decode_audio_data(&self, data: &ArrayBuffer) -> Result<Promise, JsValue> {
        let decoded = js_sys::bytes(data).and_then(|data| decode(data.to_vec())).map(|(rate, channels)| AudioBuffer::of(rate as f32, channels).into());
        Ok(Promise::kept(decoded.ok_or_else(|| "it isn't a sound that is known".into())))
    }
}

/// MPEG audio, which is what Director compresses sounds as
fn decode(data: Vec<u8>) -> Option<(u32, Vec<Vec<f32>>)> {
    use symphonia::core::{audio::SampleBuffer, codecs::DecoderOptions, errors::Error, formats::FormatOptions, formats::FormatReader, io::MediaSourceStream};
    use symphonia::default::{codecs::MpaDecoder, formats::MpaReader};

    let stream = MediaSourceStream::new(Box::new(Cursor::new(data)), Default::default());
    let mut reader = MpaReader::try_new(stream, &FormatOptions::default()).ok()?;
    let track = reader.default_track()?.codec_params.clone();
    let mut decoder = <MpaDecoder as symphonia::core::codecs::Decoder>::try_new(&track, &DecoderOptions::default()).ok()?;
    let (mut rate, mut channels) = (0, Vec::<Vec<f32>>::new());
    loop {
        let packet = match reader.next_packet() {
            Ok(packet) => packet,
            Err(Error::ResetRequired) | Err(_) => break,
        };
        let Ok(sound) = symphonia::core::codecs::Decoder::decode(&mut decoder, &packet) else { continue };
        let spec = *sound.spec();
        let count = spec.channels.count().clamp(1, 2);
        if channels.is_empty() {
            rate = spec.rate;
            channels = vec![vec![]; count];
        }
        if channels.len() != count || rate != spec.rate {
            continue;
        }
        let mut samples = SampleBuffer::<f32>::new(sound.capacity() as u64, spec);
        samples.copy_planar_ref(sound);
        let frames = samples.samples().len() / spec.channels.count();
        for (to, from) in channels.iter_mut().zip(samples.samples().chunks_exact(frames.max(1))) {
            to.extend_from_slice(from);
        }
        if channels[0].len() > MOST_FRAMES {
            break;
        }
    }
    (rate > 0 && !channels[0].is_empty()).then_some((rate, channels))
}

struct Offline {
    channels: u32,
    frames: u32,
    rate: f32,
    source: RefCell<Option<AudioBufferSourceNode>>,
}

impl OfflineAudioContext {
    pub fn new_with_number_of_channels_and_length_and_sample_rate(channels: u32, frames: u32, rate: f32) -> Result<Self, JsValue> {
        blank_buffer(channels, 1.max(frames), rate)?;
        Ok(Self::make(Offline { channels, frames, rate, source: RefCell::default() }))
    }
    pub fn create_buffer_source(&self) -> Result<AudioBufferSourceNode, JsValue> {
        let source = AudioBufferSourceNode::blank(true);
        if let Some(inner) = self.native::<Offline>() {
            *inner.source.borrow_mut() = Some(source.clone());
        }
        Ok(source)
    }
    pub fn destination(&self) -> AudioDestinationNode {
        AudioDestinationNode::make(Node::default())
    }
    pub fn start_rendering(&self) -> Result<Promise, JsValue> {
        let Some(inner) = self.native::<Offline>() else { return Err("not made".into()) };
        let source = inner.source.borrow();
        let buffer = source.as_ref().and_then(|s| s.source().buffer.borrow().clone());
        let out = blank_buffer(inner.channels, inner.frames, inner.rate)?;
        if let Some(buffer) = buffer {
            let step = buffer.sample_rate() as f64 / inner.rate as f64;
            for (to, from) in out.inner().channels.borrow_mut().iter_mut().zip(buffer.ready().iter()) {
                for (at, sample) in to.iter_mut().enumerate() {
                    let at = at as f64 * step;
                    let (whole, part) = (at as usize, at.fract() as f32);
                    let (a, b) = (from.get(whole).copied().unwrap_or(0.0), from.get(whole + 1).copied().unwrap_or(0.0));
                    *sample = a + (b - a) * part;
                }
            }
        }
        Ok(Promise::kept(Ok(out.into())))
    }
}

impl HtmlAudioElement {
    pub fn new() -> Result<Self, JsValue> {
        Self::new_with_src("")
    }
    pub fn set_src(&self, _: &str) {}
    pub fn new_with_src(_: &str) -> Result<Self, JsValue> {
        Err("there are no addresses to play".into())
    }
    pub fn play(&self) -> Result<Promise, JsValue> {
        Err("there are no addresses to play".into())
    }
    pub fn set_onended(&self, _: Option<&Function>) {}
}
