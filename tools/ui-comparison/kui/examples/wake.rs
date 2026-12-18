//! Time the first view requested from a parked window. Only one wake is
//! outstanding at once, so coalescing cannot turn lost updates into a win.
#[allow(dead_code)]
#[path = "../../scene.rs"]
mod scene;
use kui_native::{App, NodeSpec, TextStyle, Ui, Waker};
use std::{
    sync::mpsc::{self, Receiver, Sender},
    time::{Duration, Instant},
};

#[derive(Default)]
struct Worker {
    sent: Option<Receiver<Instant>>,
    ack: Option<Sender<()>>,
    received: Option<(Instant, Instant)>,
    samples: Vec<[u64; 2]>,
}

impl App for Worker {
    fn setup(&mut self, waker: Waker) {
        let (send, sent) = mpsc::channel();
        let (ack, done) = mpsc::channel();
        self.sent = Some(sent);
        self.ack = Some(ack);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(600));
            for _ in 0..50 {
                std::thread::sleep(Duration::from_millis(40));
                if send.send(Instant::now()).is_err() {
                    return;
                }
                waker.wake();
                if done.recv_timeout(Duration::from_secs(2)).is_err() {
                    return;
                }
            }
        });
    }

    fn on_wake(&mut self) {
        let start = Instant::now();
        if let Ok(sent) = self.sent.as_ref().unwrap().try_recv() {
            self.received = Some((sent, start));
        }
    }

    fn view(&mut self, ui: &mut Ui<'_>) {
        let now = Instant::now();
        if let Some((sent, received)) = self.received.take() {
            self.samples.push([
                now.duration_since(sent).as_micros() as u64,
                now.duration_since(received).as_micros() as u64,
            ]);
            let _ = self.ack.as_ref().unwrap().send(());
            if self.samples.len() == 50 {
                println!("wake {:?}", self.samples);
            }
        }
        ui.with(NodeSpec::column().fill(), |ui| {
            for i in 0..25 {
                ui.text_in(
                    NodeSpec::row().height(20.),
                    &scene::label(i, self.samples.len() as u32),
                    TextStyle::new(14.).color(ui.theme().fg),
                );
            }
        });
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    kui_native::app("Wake")
        .size(640., 560.)
        .run(Worker::default())
}
