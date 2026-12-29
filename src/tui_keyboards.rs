use crate::app_state::{AppState, ConsolePart, describe_file_channel};
use crossterm::event::KeyCode;
use ratatui::{
    prelude::*,
    widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph, Wrap},
};
use rust_i18n::t;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Screen that lists the keyboards and swell pedals of the organ and lets the user assign a real
/// one to each.
pub struct KeyboardsTuiState {
    list_state: ListState,
    /// The part that waits for the real one to be played, and since when
    learning: Option<(ConsolePart, Instant)>,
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
        let parts = state.list_console_parts();
        let file_channels = state.list_file_channels();
        let row_count = parts.len() + file_channels.len();
        let selected = self.list_state.selected().unwrap_or(0);
        let part = parts.get(selected).map(|(part, ..)| *part);
        let file_channel = selected
            .checked_sub(parts.len())
            .and_then(|i| file_channels.get(i));
        if let Some((channel, route)) = file_channel {
            let step = match key {
                KeyCode::Enter | KeyCode::Right => 1,
                KeyCode::Left => -1,
                _ => 0,
            };
            if step != 0 {
                let route = find_next_route(*route, step, state.get_keyboards().len());
                if let Err(e) = state.set_file_route(channel.channel, route) {
                    state.add_midi_log(format!("ERROR: {}", e));
                }
                return false;
            }
        }
        match key {
            KeyCode::Esc => return true,
            KeyCode::Up => self.list_state.select(Some(selected.saturating_sub(1))),
            KeyCode::Down if selected + 1 < row_count => {
                self.list_state.select(Some(selected + 1));
            }
            KeyCode::Enter | KeyCode::Char('i') if part.is_some() => {
                self.learning = part.map(|part| (part, Instant::now()));
            }
            // Most letters play notes
            KeyCode::Delete => {
                if let Some(part) = part {
                    state.clear_console_part(part);
                }
            }
            _ => {}
        }
        false
    }

    pub fn check_for_midi_input(&mut self, app_state: &Arc<Mutex<AppState>>) {
        if let Some((part, since)) = self.learning {
            let mut state = app_state.lock().unwrap();
            if state.assign_played_part(part, since).is_some() {
                self.learning = None;
            }
        }
    }
}

/// The next choice for a channel of a MIDI file: a keyboard, or none after the last one.
fn find_next_route(route: Option<u8>, step: i32, keyboard_count: usize) -> Option<u8> {
    let count = keyboard_count as i32 + 1;
    let current = route.map_or(count - 1, i32::from);
    let next = (current + step).rem_euclid(count);
    (next < count - 1).then_some(next as u8)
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

    let parts = app_state.list_console_parts();
    let items = parts.iter().map(|(_, name, input)| {
        let not_assigned = t!("keyboards.not_assigned");
        let input = input.as_deref().unwrap_or(&not_assigned);
        ListItem::new(format!(" {}\n     {}", name, input))
    });
    let keyboards = app_state.get_keyboards();
    let file_name = app_state.get_midi_file_name();
    let file_channels = app_state.list_file_channels();
    let file_items = file_channels.iter().map(|(channel, route)| {
        let keyboard = keyboards.iter().find(|(c, ..)| Some(*c) == *route);
        let off = t!("keyboards.file_off").to_string();
        let keyboard = keyboard.map_or(off, |(_, name, _)| name.clone());
        let channel = describe_file_channel(channel);
        ListItem::new(format!(
            " {} - {}\n     < {} >",
            file_name, channel, keyboard
        ))
    });
    let list = List::new(items.chain(file_items))
        .highlight_style(Style::default().fg(Color::Black).bg(Color::Cyan));
    frame.render_stateful_widget(list, layout[0], &mut state.list_state);

    let pedal_hint = if app_state.organ.enclosures.is_empty() {
        String::new()
    } else {
        t!("keyboards.pedal_hint").to_string()
    };
    let learning_name = state.learning.and_then(|(learning_part, _)| {
        parts
            .iter()
            .find(|(part, ..)| *part == learning_part)
            .map(|(_, name, _)| name)
    });
    let selected = state.list_state.selected().unwrap_or(0);
    let footer = if selected >= parts.len() && !file_channels.is_empty() {
        format!(
            "{}\n</>: {} | Esc",
            t!("keyboards.file_hint"),
            t!("keyboards.title")
        )
    } else if parts.is_empty() {
        t!("keyboards.none").to_string()
    } else if let Some(name) = learning_name {
        format!("{} '{}'", t!("midi_learn.status_listening"), name)
    } else {
        format!(
            "{} {}\nEnter: {} | Del: {} | Esc",
            t!("keyboards.hint"),
            pedal_hint,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn goes_through_all_keyboards_and_off() {
        assert_eq!(find_next_route(Some(0), 1, 2), Some(1));
        assert_eq!(find_next_route(Some(1), 1, 2), None);
        assert_eq!(find_next_route(None, 1, 2), Some(0));
        assert_eq!(find_next_route(Some(0), -1, 2), None);
        assert_eq!(find_next_route(None, -1, 2), Some(1));
    }
}
