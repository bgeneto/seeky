//! The `window.geometry` log record: where the main window is, and how large,
//! when it is created and around its first show. It holds only numbers and
//! booleans (SPEC-0017-R4), and no monitor name.

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::{PhysicalPosition, PhysicalSize, Runtime, WebviewWindow, Window};

/// The moment a record was taken.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Point {
    Created,
    BeforeFirstShow,
    AfterFirstShow,
    ChangedWhileHidden,
}

impl Point {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::BeforeFirstShow => "before_first_show",
            Self::AfterFirstShow => "after_first_show",
            Self::ChangedWhileHidden => "changed_while_hidden",
        }
    }
}

/// A window's numbers, in physical pixels. What cannot be read is zero or
/// `false`; the monitor values are zero when there is no monitor.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Geometry {
    inner_width: u32,
    inner_height: u32,
    outer_width: u32,
    outer_height: u32,
    outer_x: i32,
    outer_y: i32,
    scale: f64,
    maximized: bool,
    minimized: bool,
    visible: bool,
    monitor_width: u32,
    monitor_height: u32,
    work_x: i32,
    work_y: i32,
    work_width: u32,
    work_height: u32,
}

impl Geometry {
    pub(crate) fn read<R: Runtime>(window: &Window<R>) -> Self {
        let inner = window.inner_size().unwrap_or(PhysicalSize::new(0, 0));
        let outer = window.outer_size().unwrap_or(PhysicalSize::new(0, 0));
        let position = window
            .outer_position()
            .unwrap_or(PhysicalPosition::new(0, 0));
        let geometry = Self {
            inner_width: inner.width,
            inner_height: inner.height,
            outer_width: outer.width,
            outer_height: outer.height,
            outer_x: position.x,
            outer_y: position.y,
            scale: window.scale_factor().unwrap_or_default(),
            maximized: window.is_maximized().unwrap_or_default(),
            minimized: window.is_minimized().unwrap_or_default(),
            visible: window.is_visible().unwrap_or_default(),
            ..Self::default()
        };
        let monitor = window
            .current_monitor()
            .ok()
            .flatten()
            .or_else(|| window.primary_monitor().ok().flatten());
        let Some(monitor) = monitor else {
            return geometry;
        };
        let size = monitor.size();
        let work = monitor.work_area();
        Self {
            monitor_width: size.width,
            monitor_height: size.height,
            work_x: work.position.x,
            work_y: work.position.y,
            work_width: work.size.width,
            work_height: work.size.height,
            ..geometry
        }
    }
}

pub(crate) fn record(point: Point, geometry: &Geometry) {
    tracing::info!(
        target: "seeky::startup",
        step = "window.geometry",
        point = point.as_str(),
        inner_width = geometry.inner_width,
        inner_height = geometry.inner_height,
        outer_width = geometry.outer_width,
        outer_height = geometry.outer_height,
        outer_x = geometry.outer_x,
        outer_y = geometry.outer_y,
        scale = geometry.scale,
        maximized = geometry.maximized,
        minimized = geometry.minimized,
        visible = geometry.visible,
        monitor_width = geometry.monitor_width,
        monitor_height = geometry.monitor_height,
        work_x = geometry.work_x,
        work_y = geometry.work_y,
        work_width = geometry.work_width,
        work_height = geometry.work_height,
    );
}

/// Read a webview window's numbers and record them.
pub(crate) fn record_webview_window<R: Runtime>(point: Point, window: &WebviewWindow<R>) {
    record(point, &Geometry::read(&window.as_ref().window()));
}

/// Who gets to record the first show of the run: the first to claim it.
#[derive(Default)]
pub(crate) struct FirstShow(AtomicBool);

impl FirstShow {
    /// `true` exactly once.
    pub(crate) fn claim(&self) -> bool {
        !self.0.swap(true, Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex, PoisonError};
    use tracing::field::{Field, Visit};
    use tracing_subscriber::layer::{Context, Layer, SubscriberExt};

    #[derive(Debug, Eq, PartialEq)]
    enum Value {
        Number,
        Boolean,
        Text(String),
    }

    type Fields = Vec<(&'static str, Value)>;

    struct Collect<'a>(&'a mut Fields);

    impl Visit for Collect<'_> {
        fn record_i64(&mut self, field: &Field, _: i64) {
            self.0.push((field.name(), Value::Number));
        }

        fn record_u64(&mut self, field: &Field, _: u64) {
            self.0.push((field.name(), Value::Number));
        }

        fn record_f64(&mut self, field: &Field, _: f64) {
            self.0.push((field.name(), Value::Number));
        }

        fn record_bool(&mut self, field: &Field, _: bool) {
            self.0.push((field.name(), Value::Boolean));
        }

        fn record_str(&mut self, field: &Field, value: &str) {
            self.0.push((field.name(), Value::Text(value.to_owned())));
        }

        fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
            self.0
                .push((field.name(), Value::Text(format!("{value:?}"))));
        }
    }

    #[derive(Clone, Default)]
    struct Events(Arc<Mutex<Vec<Fields>>>);

    impl<S: tracing::Subscriber> Layer<S> for Events {
        fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
            let mut fields = Fields::new();
            event.record(&mut Collect(&mut fields));
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(fields);
        }
    }

    // SPEC-0017-R4
    #[test]
    fn window_geometry_record_has_only_numbers() {
        let points = [
            (Point::Created, "created"),
            (Point::BeforeFirstShow, "before_first_show"),
            (Point::AfterFirstShow, "after_first_show"),
            (Point::ChangedWhileHidden, "changed_while_hidden"),
        ];
        let events = Events::default();
        let subscriber = tracing_subscriber::registry().with(events.clone());
        tracing::subscriber::with_default(subscriber, || {
            for (point, _) in points {
                record(point, &Geometry::default());
            }
        });

        let events = events.0.lock().unwrap_or_else(PoisonError::into_inner);
        assert_eq!(events.len(), points.len());
        for (fields, (_, name)) in events.iter().zip(points) {
            let text: Vec<(&str, &str)> = fields
                .iter()
                .filter_map(|(field, value)| match value {
                    Value::Text(text) => Some((*field, text.as_str())),
                    Value::Number | Value::Boolean => None,
                })
                .collect();
            assert_eq!(text, [("step", "window.geometry"), ("point", name)]);
            assert_eq!(fields.len(), 18, "{fields:?}");
        }
    }

    #[test]
    fn the_first_show_is_claimed_once() {
        let first_show = FirstShow::default();
        assert!(first_show.claim());
        assert!(!first_show.claim());
        assert!(!first_show.claim());
    }
}
