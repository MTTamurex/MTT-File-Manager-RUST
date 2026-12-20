//! Streaming variant of the 0.24 backend's alert parser. The renderer and
//! text search must agree on which events the displayed title replaces.
use std::ops::{ControlFlow, Range};

use egui_commonmark_backend::alerts::{Alert, AlertBundle, try_get_alert};
use pulldown_cmark::{Event, Tag};

/// Feed events immediately following an opening quote, up to the first
/// `Break`. Its value is the recognized alert, if any.
#[derive(Default)]
pub struct AlertPrefix {
    count: usize,
    title: String,
}

impl AlertPrefix {
    pub fn push<'a>(
        &mut self,
        event: &Event<'_>,
        alerts: &'a AlertBundle,
    ) -> ControlFlow<Option<&'a Alert>> {
        if self.count == 0 && !matches!(event, Event::Start(Tag::Paragraph)) {
            return ControlFlow::Break(None);
        }
        self.count += 1;
        match event {
            Event::Start(Tag::Image { .. }) => return ControlFlow::Break(None),
            Event::Text(text) => {
                if self.title.is_empty() && !text.starts_with('[') {
                    return ControlFlow::Break(None);
                }
                self.title.push_str(text);
            }
            Event::End(_) | Event::SoftBreak | Event::HardBreak => {
                return ControlFlow::Break(try_get_alert(alerts, &self.title));
            }
            _ => {}
        }
        ControlFlow::Continue(())
    }
}

pub(crate) fn take_alert<'a>(
    alerts: &'a AlertBundle,
    events: &mut Vec<(Event<'_>, Range<usize>)>,
) -> Option<&'a Alert> {
    let mut prefix = AlertPrefix::default();
    let alert = events
        .iter()
        .try_for_each(|(event, _)| prefix.push(event, alerts))
        .break_value()??;
    // On a line break the paragraph continues into the alert body.
    let keep = usize::from(!matches!(events[prefix.count - 1].0, Event::End(_)));
    events.drain(keep..prefix.count);
    Some(alert)
}
