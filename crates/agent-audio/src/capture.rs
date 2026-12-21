use std::io::Cursor;
use std::thread::JoinHandle;

use pipewire as pw;
use pw::{properties::properties, spa};
use ringbuf::HeapProd;
use ringbuf::traits::Producer;
use spa::param::format::{MediaSubtype, MediaType};
use spa::param::format_utils;
use spa::pod::Pod;
use tracing::{debug, warn};

use crate::error::AudioError;

#[derive(Clone, Debug)]
pub struct AudioInputConfig {
    pub target_source: Option<String>,
    pub sample_rate_hz: u32,
    pub channels: u32,
}

impl Default for AudioInputConfig {
    fn default() -> Self {
        Self {
            target_source: Some("ec_source".to_owned()),
            sample_rate_hz: 16_000,
            channels: 1,
        }
    }
}

pub struct PipeWireCapture {
    stop_tx: pw::channel::Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl PipeWireCapture {
    pub fn spawn(config: AudioInputConfig, producer: HeapProd<f32>) -> Result<Self, AudioError> {
        let (stop_tx, stop_rx) = pw::channel::channel::<()>();
        let thread = std::thread::Builder::new()
            .name("vaansen-pw-audio".to_owned())
            .spawn(move || {
                if let Err(err) = run_pipewire_loop(&config, producer, stop_rx) {
                    warn!(?err, "pipewire audio capture loop exited with error");
                }
            })?;

        Ok(Self {
            stop_tx,
            thread: Some(thread),
        })
    }
}

impl Drop for PipeWireCapture {
    fn drop(&mut self) {
        let _ = self.stop_tx.send(());
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

struct CaptureUserData {
    producer: HeapProd<f32>,
    channels: usize,
}

fn run_pipewire_loop(
    config: &AudioInputConfig,
    producer: HeapProd<f32>,
    stop_rx: pw::channel::Receiver<()>,
) -> Result<(), AudioError> {
    pw::init();

    let mainloop = pw::main_loop::MainLoopRc::new(None)?;
    let mainloop_quit = mainloop.clone();
    let _stop_listener = stop_rx.attach(mainloop.loop_(), move |_| {
        mainloop_quit.quit();
    });

    let context = pw::context::ContextRc::new(&mainloop, None)?;
    let core = context.connect_rc(None)?;

    let mut props = properties! {
        *pw::keys::MEDIA_TYPE => "Audio",
        *pw::keys::MEDIA_CATEGORY => "Capture",
        *pw::keys::MEDIA_ROLE => "Communication",
    };
    if let Some(target) = &config.target_source {
        props.insert(*pw::keys::TARGET_OBJECT, target.as_str());
    }

    let stream = pw::stream::StreamBox::new(&core, "vaansen-mic-capture", props)?;
    let user_data = CaptureUserData {
        producer,
        channels: config.channels.max(1) as usize,
    };

    let _listener = stream
        .add_local_listener_with_user_data(user_data)
        .param_changed(|_, user_data, id, param| {
            let Some(param) = param else {
                return;
            };
            if id != spa::param::ParamType::Format.as_raw() {
                return;
            }
            if let Ok((MediaType::Audio, MediaSubtype::Raw)) = format_utils::parse_format(param) {
                let mut info = spa::param::audio::AudioInfoRaw::new();
                if info.parse(param).is_ok() {
                    user_data.channels = info.channels().max(1) as usize;
                    debug!(
                        rate = info.rate(),
                        channels = info.channels(),
                        "pipewire capture format negotiated"
                    );
                }
            }
        })
        .process(|stream, user_data| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let datas = buffer.datas_mut();
            let Some(data) = datas.first_mut() else {
                return;
            };
            let chunk_bytes = data.chunk().size() as usize;
            let Some(raw) = data.data() else {
                return;
            };
            let valid_len = chunk_bytes.min(raw.len());
            let sample_bytes = std::mem::size_of::<f32>();
            let ch = user_data.channels;

            for frame_chunk in raw[..valid_len].chunks_exact(sample_bytes * ch) {
                if let Ok(bytes) = frame_chunk[..sample_bytes].try_into() {
                    let sample = f32::from_le_bytes(bytes);
                    let _ = user_data.producer.try_push(sample);
                }
            }
        })
        .register()?;

    let mut audio_info = spa::param::audio::AudioInfoRaw::new();
    audio_info.set_format(spa::param::audio::AudioFormat::F32LE);
    audio_info.set_rate(config.sample_rate_hz);
    audio_info.set_channels(config.channels);

    let obj = spa::pod::Object {
        type_: spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
        id: spa::param::ParamType::EnumFormat.as_raw(),
        properties: audio_info.into(),
    };
    let values: Vec<u8> = spa::pod::serialize::PodSerializer::serialize(
        Cursor::new(Vec::new()),
        &spa::pod::Value::Object(obj),
    )
    .map_err(|_| AudioError::SpaPodSerialize)?
    .0
    .into_inner();

    let pod = Pod::from_bytes(&values).ok_or(AudioError::SpaPodInvalid)?;
    let mut params = [pod];

    stream.connect(
        spa::utils::Direction::Input,
        None,
        pw::stream::StreamFlags::AUTOCONNECT
            | pw::stream::StreamFlags::MAP_BUFFERS
            | pw::stream::StreamFlags::RT_PROCESS,
        &mut params,
    )?;

    mainloop.run();
    Ok(())
}
