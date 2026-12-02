use std::sync::mpsc::{channel, Receiver, Sender};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskEvent {
    OpenCardTeaching { viewer_mode: String },
}

#[derive(Debug, Clone, Default)]
pub struct EventSink {
    tx: Option<Sender<TaskEvent>>,
}

impl EventSink {
    pub fn channel() -> (Self, Receiver<TaskEvent>) {
        let (tx, rx) = channel();
        (Self { tx: Some(tx) }, rx)
    }

    pub fn emit(&self, event: TaskEvent) {
        tracing::debug!("Task event: {event:?}");
        if let Some(tx) = &self.tx {
            let _ = tx.send(event);
        }
    }
}
