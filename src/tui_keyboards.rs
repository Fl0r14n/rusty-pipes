use crate::app_state::AppState;
use crossterm::event::KeyCode;
use ratatui::{
    prelude::*,
    widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph, Wrap},
};
use rust_i18n::t;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Screen that lists the keyboards of the organ and lets the user assign a real one to each.
pub struct KeyboardsTuiState {
    list_state: ListState,
    /// The channel of the keyboard that waits for a key, and since when
    learning: Option<(u8, Instant)>,
}

impl KeyboardsTuiState {
    pub fn new() -> Self {
        Self {
            list_state: ListState::default().with_selected(Some(0)),
            learning: None,
        }
    }

    /// Returns true if the screen should be closed.
    pub fn handle_input(&mut self, key: KeyCode, app_state: &Arc<Mutex<AppState>>) -> bool {
        if self.learning.is_some() {
            if key == KeyCode::Esc {
                self.learning = None;
            }
            return false;
        }

        let mut state = app_state.lock().unwrap();
        let keyboards = state.get_keyboards();
        let selected = self.list_state.selected().unwrap_or(0);
        let channel = keyboards.get(selected).map(|(channel, ..)| *channel);
        match key {
            KeyCode::Esc => return true,
            KeyCode::Up => self.list_state.select(Some(selected.saturating_sub(1))),
            KeyCode::Down if selected + 1 < keyboards.len() => {
                self.list_state.select(Some(selected + 1));
            }
            KeyCode::Enter | KeyCode::Char('i') => {
                self.learning = channel.map(|channel| (channel, Instant::now()));
            }
            // Most letters play notes
            KeyCode::Delete => {
                if let Some(channel) = channel {
                    state.clear_keyboard(channel);
                }
            }
            _ => {}
        }
        false
    }

    pub fn check_for_midi_input(&mut self, app_state: &Arc<Mutex<AppState>>) {
        if let Some((channel, since)) = self.learning {
            let mut state = app_state.lock().unwrap();
            if state.assign_pressed_keyboard(channel, since).is_some() {
                self.learning = None;
            }
        }
    }
}

pub fn draw_keyboards(frame: &mut Frame, state: &mut KeyboardsTuiState, app_state: &AppState) {
    let area = frame.area();
    frame.render_widget(Clear, area);
    frame.render_widget(
        Block::default()
            .title(format!(" {} ", t!("keyboards.title")))
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::Cyan)),
        area,
    );
    let layout = Layout::default()
        .direction(Direction::Vertical)
        .margin(1)
        .constraints([Constraint::Min(5), Constraint::Length(4)])
        .split(area);

    let keyboards = app_state.get_keyboards();
    let items = keyboards.iter().map(|(_, name, input)| {
        let input = match input {
            Some(input) => format!(
                "{}, {}",
                input.device,
                t!("midi_learn.channel_fmt", num = input.channel + 1)
            ),
            None => t!("keyboards.not_assigned").to_string(),
        };
        ListItem::new(format!(" {}\n     {}", name, input))
    });
    let list = List::new(items).highlight_style(Style::default().fg(Color::Black).bg(Color::Cyan));
    frame.render_stateful_widget(list, layout[0], &mut state.list_state);

    let learning_name = state.learning.and_then(|(learning_channel, _)| {
        keyboards
            .iter()
            .find(|(channel, ..)| *channel == learning_channel)
            .map(|(_, name, _)| name)
    });
    let footer = if keyboards.is_empty() {
        t!("keyboards.none").to_string()
    } else if let Some(name) = learning_name {
        format!("{} '{}'", t!("midi_learn.status_listening"), name)
    } else {
        format!(
            "{}\nEnter: {} | Del: {} | Esc",
            t!("keyboards.hint"),
            t!("midi_learn.btn_learn"),
            t!("midi_learn.btn_clear")
        )
    };
    let color = if learning_name.is_some() {
        Color::Yellow
    } else {
        Color::White
    };
    frame.render_widget(
        Paragraph::new(footer)
            .wrap(Wrap { trim: true })
            .style(Style::default().fg(color))
            .block(Block::default().borders(Borders::TOP)),
        layout[1],
    );
}
