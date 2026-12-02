use std::cell::RefCell;
use std::sync::Once;

use tb_app::protocol::JsonLayer;
use tracing::{Event, Subscriber};
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::Layer;

thread_local! {
    static LAYERS: RefCell<Vec<JsonLayer>> = const { RefCell::new(Vec::new()) };
}

struct ThreadRouted;

impl<S: Subscriber> Layer<S> for ThreadRouted {
    fn on_event(&self, event: &Event<'_>, ctx: Context<'_, S>) {
        LAYERS.with(|layers| {
            if let Some(layer) = layers.borrow().last() {
                layer.on_event(event, ctx);
            }
        });
    }
}

pub fn with_layer<T>(layer: JsonLayer, f: impl FnOnce() -> T) -> T {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| {
        tracing::subscriber::set_global_default(tracing_subscriber::registry().with(ThreadRouted))
            .expect("one global subscriber per test binary");
    });
    LAYERS.with(|layers| layers.borrow_mut().push(layer));
    let result = f();
    LAYERS.with(|layers| layers.borrow_mut().pop());
    result
}
