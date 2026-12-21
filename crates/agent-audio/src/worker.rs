use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use ringbuf::HeapCons;
use ringbuf::traits::Consumer;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};

use crate::error::AudioError;
use crate::vad::{FRAME_SAMPLES_16K, SileroVad, VadConfig, VadEvent};

pub struct VadWorker {
    stop_flag: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl VadWorker {
    pub fn spawn(
        vad_config: VadConfig,
        mut consumer: HeapCons<f32>,
        event_tx: mpsc::Sender<VadEvent>,
        agent_speaking: Arc<AtomicBool>,
        barge_in_token: CancellationToken,
    ) -> Result<Self, AudioError> {
        let mut vad = SileroVad::new_bundled(vad_config)?;
        let stop_flag = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stop_flag);

        let thread = std::thread::Builder::new()
            .name("vaansen-silero-vad".to_owned())
            .spawn(move || {
                let mut frame = [0.0_f32; FRAME_SAMPLES_16K];
                let mut filled = 0_usize;

                while !worker_stop.load(Ordering::Relaxed) {
                    let popped = consumer.pop_slice(&mut frame[filled..]);
                    if popped == 0 {
                        std::thread::sleep(Duration::from_millis(4));
                        continue;
                    }
                    filled += popped;
                    if filled < FRAME_SAMPLES_16K {
                        continue;
                    }
                    filled = 0;

                    match vad.process_frame(&frame) {
                        Ok(events) => {
                            for ev in events {
                                if matches!(ev, VadEvent::Start { .. })
                                    && agent_speaking.load(Ordering::Acquire)
                                {
                                    debug!("barge-in detected: cancelling active speech/action");
                                    barge_in_token.cancel();
                                }
                                if event_tx.try_send(ev).is_err() {
                                    debug!("vad event channel full or closed; dropping event");
                                }
                            }
                        }
                        Err(err) => {
                            warn!(?err, "silero inference error");
                        }
                    }
                }
            })?;

        Ok(Self {
            stop_flag,
            thread: Some(thread),
        })
    }
}

impl Drop for VadWorker {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ringbuf::HeapRb;
    use ringbuf::traits::{Producer, Split};

    #[test]
    fn vad_worker_starts_and_stops_cleanly() {
        let rb = HeapRb::<f32>::new(FRAME_SAMPLES_16K * 8);
        let (mut prod, cons) = rb.split();
        let (tx, _rx) = mpsc::channel(16);
        let speaking = Arc::new(AtomicBool::new(false));
        let token = CancellationToken::new();

        let worker = VadWorker::spawn(VadConfig::default(), cons, tx, speaking, token)
            .expect("spawn vad worker");
        let silence = [0.0_f32; FRAME_SAMPLES_16K];
        let _ = prod.push_slice(&silence);
        std::thread::sleep(Duration::from_millis(20));
        drop(worker);
    }
}
