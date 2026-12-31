//! A number to type, with − and + beside it: what Settings has for every
//! amount. Any value from the least to the most can be typed, with or without
//! its unit; the buttons and arrow keys go by a step that suits it.
//!
//! Some have a word for one more choice ("Automatic", "Off"). It lies below
//! the least, can be typed too, and going up from it starts at a usual value.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;

/// A value is used once it has stood this long: − or + held down goes past
/// many, and some of them begin an encoder anew.
const STANDS: Duration = Duration::from_millis(300);

/// What a number may be.
#[derive(Clone, Copy, Debug)]
pub struct Number {
    pub least: f64,
    pub most: f64,
    pub step: f64,
    pub unit: &'static str,
    /// The word for none, and where going up from it starts.
    pub none: Option<(&'static str, f64)>,
}

impl Number {
    pub const fn new(least: f64, most: f64, step: f64, unit: &'static str) -> Self {
        Self { least, most, step, unit, none: None }
    }

    pub const fn or(self, word: &'static str, start: f64) -> Self {
        Self { none: Some((word, start)), ..self }
    }

    /// Whether `value` can be set; 0 is none.
    pub fn takes(&self, value: f64) -> bool {
        (self.none.is_some() && value == 0.0) || (self.least..=self.most).contains(&value)
    }

    fn text(&self, value: f64) -> String {
        match self.none {
            Some((word, _)) if value == 0.0 => word.to_owned(),
            _ => {
                let number = format!("{value:.2}");
                let number = number.trim_end_matches('0').trim_end_matches('.');
                match self.unit {
                    "" => number.to_owned(),
                    unit @ ("%" | "×") => format!("{number}{unit}"),
                    unit => format!("{number} {unit}"),
                }
            }
        }
    }

    /// What was typed, brought within what it may be; nothing for what is
    /// not a number.
    fn parse(&self, text: &str) -> Option<f64> {
        let text = text.trim().to_lowercase();
        if self.none.is_some_and(|(word, _)| text.is_empty() || word.to_lowercase() == text) {
            return Some(0.0);
        }
        let end = text.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | ',' | '-'))).unwrap_or(text.len());
        let (number, unit) = text.split_at(end);
        let number: f64 = number.replace(',', ".").parse().ok()?;
        let times = match (self.unit.to_lowercase().as_str(), unit.trim()) {
            (_, "") | ("×", "x" | "*") => 1.0,
            (own, unit) if own == unit => 1.0,
            ("ms", "s") | ("kbps", "mbps") => 1000.0,
            ("s", "ms") | ("mbps", "kbps") => 0.001,
            _ => return None,
        };
        let value = (number * times * 100.0).round() / 100.0;
        if self.none.is_some() && value <= 0.0 { Some(0.0) } else { Some(value.clamp(self.least, self.most)) }
    }

    /// Where a step that went from `last` to `value` ends.
    fn stepped(&self, last: f64, value: f64) -> f64 {
        match self.none {
            Some((_, start)) if last == 0.0 && value > 0.0 => start,
            // The least is not stepped over on the way down.
            Some(_) if value < self.least => if last > self.least { self.least } else { 0.0 },
            _ => value,
        }
    }
}

type Told = Box<dyn Fn(Option<f64>)>;

#[derive(Default)]
struct State {
    last: Cell<f64>,
    typed: Cell<Option<f64>>,
    told: RefCell<Vec<Told>>,
    /// Counts down to telling.
    waiting: RefCell<Option<glib::SourceId>>,
}

#[derive(Clone)]
pub(crate) struct NumberBox {
    spin: gtk::SpinButton,
    kind: Number,
    state: Rc<State>,
}

impl NumberBox {
    pub(crate) fn new(kind: Number, value: Option<f64>) -> Self {
        let lowest = if kind.none.is_some() { 0.0 } else { kind.least };
        let spin = gtk::SpinButton::with_range(lowest, kind.most, kind.step);
        spin.set_digits(2);
        spin.set_numeric(false);
        spin.set_valign(gtk::Align::Center);
        spin.set_update_policy(gtk::SpinButtonUpdatePolicy::IfValid);
        // The wheel scrolls the page, also with the pointer on this.
        let controllers = spin.observe_controllers();
        for wheel in (0..controllers.n_items()).filter_map(|at| controllers.item(at).and_downcast::<gtk::EventControllerScroll>()) {
            wheel.set_propagation_phase(gtk::PropagationPhase::None);
        }
        let longest = [lowest, kind.least, kind.most, kind.least + kind.step].map(|value| kind.text(value).chars().count());
        let longest = longest.into_iter().max().unwrap_or(0) as i32;
        spin.set_width_chars(longest);
        spin.set_max_width_chars(longest);
        spin.connect_output(move |spin| {
            spin.set_text(&kind.text(spin.value()));
            glib::Propagation::Stop
        });
        let state = Rc::new(State::default());
        let typed = state.clone();
        spin.connect_input(move |spin| {
            let value = kind.parse(&spin.text());
            typed.typed.set(value);
            // Not a number: what it was stands there again.
            Some(value.ok_or(()))
        });
        let this = Self { spin, kind, state };
        this.set(value);
        this.state.last.set(this.spin.value());
        this.spin.set_text(&kind.text(this.spin.value()));
        let state = this.state.clone();
        this.spin.connect_value_changed(move |spin| {
            let (value, last) = (spin.value(), state.last.get());
            let typed = state.typed.take() == Some(value);
            let wanted = if typed || value == last { value } else { kind.stepped(last, value) };
            state.last.set(wanted);
            if wanted != value {
                spin.set_value(wanted);
                return;
            }
            let own = Rc::downgrade(&state);
            let timer = glib::timeout_add_local_once(STANDS, move || {
                if let Some(state) = own.upgrade() {
                    state.waiting.take();
                    state.tell();
                }
            });
            if let Some(before) = state.waiting.replace(Some(timer)) {
                before.remove();
            }
        });
        // Settings closed right after: it counts all the same.
        let state = this.state.clone();
        this.spin.connect_unmap(move |_| {
            if let Some(timer) = state.waiting.take() {
                timer.remove();
                state.tell();
            }
        });
        this
    }

    pub(crate) fn widget(&self) -> &gtk::SpinButton {
        &self.spin
    }

    /// Nothing where the word for none stands.
    pub(crate) fn value(&self) -> Option<f64> {
        some(self.kind, self.spin.value())
    }

    pub(crate) fn set(&self, value: Option<f64>) {
        let value = value.unwrap_or(0.0);
        let value = if self.kind.takes(value) { value } else { value.clamp(self.kind.least, self.kind.most) };
        self.state.last.set(value);
        self.spin.set_value(value);
    }

    /// Tells what it is set to, once it has stood for a moment.
    pub(crate) fn on_change(&self, told: impl Fn(Option<f64>) + 'static) {
        let kind = self.kind;
        self.state.told.borrow_mut().push(Box::new(move |value| told(value.and_then(|value| some(kind, value)))));
    }
}

impl State {
    fn tell(&self) {
        for told in &*self.told.borrow() {
            told(Some(self.last.get()));
        }
    }
}

fn some(kind: Number, value: f64) -> Option<f64> {
    (kind.none.is_none() || value != 0.0).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DELAY: Number = Number::new(20.0, 200.0, 10.0, "ms");
    const RATE: Number = Number::new(500.0, 50_000.0, 500.0, "kbps").or("Automatic", 2500.0);
    const TIMES: Number = Number::new(1.0, 10.0, 1.0, "×");

    #[test]
    fn what_is_typed_is_understood() {
        assert_eq!(TIMES.parse("2.5"), Some(2.5));
        assert_eq!(TIMES.parse(" 2,5× "), Some(2.5));
        assert_eq!(TIMES.parse("3x"), Some(3.0));
        assert_eq!(TIMES.parse("99"), Some(10.0));
        assert_eq!(TIMES.parse("0"), Some(1.0));
        assert_eq!(TIMES.parse("loud"), None);
        assert_eq!(TIMES.parse(""), None);
        assert_eq!(DELAY.parse("0.1 s"), Some(100.0));
        assert_eq!(RATE.parse("4 Mbps"), Some(4000.0));
        assert_eq!(RATE.parse("automatic"), Some(0.0));
        assert_eq!(RATE.parse(""), Some(0.0));
        assert_eq!(RATE.parse("3"), Some(500.0));
        assert_eq!(RATE.parse("4 ms"), None);
    }

    #[test]
    fn every_value_reads_back_as_it_stands() {
        for kind in [DELAY, RATE, TIMES] {
            for value in [kind.least, kind.most, kind.least + 0.25, kind.least + kind.step] {
                assert_eq!(kind.parse(&kind.text(value)), Some(value), "{}", kind.text(value));
            }
        }
        assert_eq!((TIMES.text(3.0), TIMES.text(2.5), RATE.text(0.0)), ("3×".into(), "2.5×".into(), "Automatic".into()));
    }

    #[gtk::test]
    fn the_box_is_typed_in_and_stepped() {
        if !gtk::is_initialized() {
            return;
        }
        let number = NumberBox::new(RATE, None);
        let told = Rc::new(RefCell::new(Vec::new()));
        let heard = told.clone();
        number.on_change(move |value| heard.borrow_mut().push(value));
        let spin = number.widget().clone();
        assert_eq!((spin.text().as_str(), number.value()), ("Automatic", None));
        let step = |way| spin.spin(way, 500.0);
        step(gtk::SpinType::StepForward);
        assert_eq!((spin.text().as_str(), number.value()), ("2500 kbps", Some(2500.0)));
        let enter = |text: &str| {
            spin.set_text(text);
            spin.update();
            (spin.text().to_string(), number.value())
        };
        assert_eq!(enter("3333"), ("3333 kbps".into(), Some(3333.0)));
        // The same number as the last step's is no step.
        assert_eq!(enter("auto"), ("3333 kbps".into(), Some(3333.0)));
        assert_eq!(enter("Automatic"), ("Automatic".into(), None));
        assert_eq!(enter("500"), ("500 kbps".into(), Some(500.0)));
        step(gtk::SpinType::StepBackward);
        assert_eq!(number.value(), None);
        assert_eq!(enter("6 Mbps"), ("6000 kbps".into(), Some(6000.0)));
        // Told once, of where it ended.
        assert!(told.borrow().is_empty());
        let context = glib::MainContext::default();
        let until = std::time::Instant::now() + STANDS * 4;
        while told.borrow().is_empty() && std::time::Instant::now() < until {
            context.iteration(true);
        }
        assert_eq!(*told.borrow(), [Some(6000.0)]);

        let times = NumberBox::new(TIMES, Some(3.0));
        assert_eq!(times.widget().text(), "3×");
        times.widget().set_text("2.5");
        times.widget().update();
        assert_eq!((times.widget().text().as_str(), times.value()), ("2.5×", Some(2.5)));
        times.widget().spin(gtk::SpinType::StepForward, 1.0);
        assert_eq!(times.value(), Some(3.5));
    }

    #[test]
    fn steps_go_through_the_word_for_none() {
        assert_eq!(RATE.stepped(0.0, 500.0), 2500.0);
        assert_eq!(RATE.stepped(700.0, 200.0), 500.0);
        assert_eq!(RATE.stepped(500.0, 0.0), 0.0);
        assert_eq!(RATE.stepped(2500.0, 3000.0), 3000.0);
        assert_eq!(DELAY.stepped(30.0, 20.0), 20.0);
    }
}
