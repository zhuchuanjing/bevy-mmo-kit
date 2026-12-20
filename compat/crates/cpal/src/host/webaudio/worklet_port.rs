use std::{cell::RefCell, rc::Rc, sync::Arc};

use js_sys::{Array, ArrayBuffer, Float32Array, Reflect};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    AudioContext, AudioWorkletNode, AudioWorkletNodeOptions, Blob, BlobPropertyBag, Event,
    MessageEvent, MessagePort, Url,
};

use super::{
    Data, Error, ErrorCallbackArc, ErrorKind, OutputCallbackInfo, OutputDataCallbackArc,
    OutputStreamTimestamp, SUPPORTED_SAMPLE_FORMAT, StreamConfig, StreamInstant,
};

const QUEUE_BUFFERS: usize = 3;

pub(super) struct Output {
    _ready: Rc<RefCell<Option<Connected>>>,
}

struct Connected {
    node: AudioWorkletNode,
    port: MessagePort,
    _refill: Closure<dyn FnMut(MessageEvent)>,
    _error: Closure<dyn FnMut(Event)>,
}

impl Drop for Connected {
    fn drop(&mut self) {
        self.port.set_onmessage(None);
        self.port.close();
        self.node.set_onprocessorerror(None);
        let _ = self.node.disconnect();
    }
}

fn report(callback: &ErrorCallbackArc, message: &str, error: JsValue) {
    (callback.lock().unwrap_or_else(|e| e.into_inner()))(Error::with_message(
        ErrorKind::StreamInvalidated,
        format!("{message}: {error:?}"),
    ));
}

impl Output {
    pub(super) fn new(
        context: Arc<AudioContext>,
        config: StreamConfig,
        frames: usize,
        sample_count: usize,
        data: OutputDataCallbackArc,
        errors: ErrorCallbackArc,
    ) -> Result<Self, Error> {
        let bytes = sample_count
            .checked_mul(size_of::<f32>())
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| {
                Error::with_message(
                    ErrorKind::UnsupportedConfig,
                    "AudioWorklet buffer is too large",
                )
            })?;
        let ready = Rc::new(RefCell::new(None));
        let pending = Rc::downgrade(&ready);
        spawn_local(async move {
            let loading = async {
                let worklet = context.audio_worklet()?;
                let mime = BlobPropertyBag::new();
                mime.set_type("text/javascript");
                let source = Array::of1(&JsValue::from_str(include_str!("worklet_port.js")));
                let url = Url::create_object_url_with_blob(
                    &Blob::new_with_str_sequence_and_options(&source, &mime)?,
                )?;
                let loaded = match worklet.add_module(&url) {
                    Ok(module) => JsFuture::from(module).await,
                    Err(error) => Err(error),
                };
                let _ = Url::revoke_object_url(&url);
                loaded
            }
            .await;
            let Some(ready) = pending.upgrade() else {
                return;
            };
            match loading.and_then(|_| {
                connect(
                    context,
                    config,
                    frames,
                    sample_count,
                    bytes,
                    data,
                    errors.clone(),
                )
            }) {
                Ok(output) => *ready.borrow_mut() = Some(output),
                Err(error) => report(&errors, "Failed to start AudioWorklet output", error),
            }
        });
        Ok(Self { _ready: ready })
    }
}

fn connect(
    context: Arc<AudioContext>,
    config: StreamConfig,
    frames: usize,
    sample_count: usize,
    bytes: u32,
    data: OutputDataCallbackArc,
    errors: ErrorCallbackArc,
) -> Result<Connected, JsValue> {
    let options = AudioWorkletNodeOptions::new();
    options.set_number_of_inputs(0);
    options.set_output_channel_count(&Array::of1(&JsValue::from(config.channels)));
    let node = AudioWorkletNode::new_with_options(&context, "CpalPortProcessor", &options)?;
    let port = node.port()?;
    let audio = context.clone();
    let send = port.clone();
    let block_time = frames as f64 / f64::from(config.sample_rate);
    let mut next_start = audio.current_time();
    let mut samples = vec![0.0f32; sample_count];
    let mut refill = move |buffer: ArrayBuffer| -> Result<(), JsValue> {
        let now = audio.current_time();
        let read_latency = |name| {
            Reflect::get(audio.as_ref(), &JsValue::from_str(name))
                .ok()
                .and_then(|v| v.as_f64())
                .filter(|v| v.is_finite() && *v >= 0.0)
                .unwrap_or_default()
        };
        let start = next_start.max(now);
        let playback = start + read_latency("baseLatency") + read_latency("outputLatency");
        next_start = start + block_time;
        samples.fill(0.0);
        let mut pcm = unsafe {
            Data::from_parts(
                samples.as_mut_ptr().cast(),
                samples.len(),
                SUPPORTED_SAMPLE_FORMAT,
            )
        };
        let info = OutputCallbackInfo {
            timestamp: OutputStreamTimestamp {
                callback: StreamInstant::from_secs_f64(now),
                playback: StreamInstant::from_secs_f64(playback),
            },
        };
        (data
            .lock()
            .map_err(|_| JsValue::from_str("Audio output callback lock was poisoned"))?)(
            &mut pcm, &info,
        );
        Float32Array::new(&buffer).copy_from(&samples);
        send.post_message_with_transferable(buffer.as_ref(), &Array::of1(buffer.as_ref()))
    };
    // Prime a bounded queue before connecting. The worklet returns each consumed buffer for reuse.
    for _ in 0..QUEUE_BUFFERS {
        refill(ArrayBuffer::new(bytes))?;
    }
    let refill_errors = errors.clone();
    let refill = Closure::wrap(Box::new(move |event: MessageEvent| {
        let result = event.data().dyn_into::<ArrayBuffer>().and_then(&mut refill);
        if let Err(error) = result {
            report(
                &refill_errors,
                "Failed to refill AudioWorklet output",
                error,
            );
        }
    }) as Box<dyn FnMut(_)>);
    let processor_error = Closure::wrap(Box::new(move |event: Event| {
        report(&errors, "AudioWorklet processor failed", event.into());
    }) as Box<dyn FnMut(_)>);
    port.set_onmessage(Some(refill.as_ref().unchecked_ref()));
    node.set_onprocessorerror(Some(processor_error.as_ref().unchecked_ref()));
    let output = Connected {
        node,
        port,
        _refill: refill,
        _error: processor_error,
    };
    output
        .node
        .connect_with_audio_node(&context.destination())?;
    Ok(output)
}
