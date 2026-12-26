use serde::Serialize;

use alacritty_config_derive::ConfigDeserialize;

use crate::config::ui_config::Percentage;
use crate::display::color::Rgb;

#[derive(ConfigDeserialize, Serialize, Clone, Debug, PartialEq)]
pub struct PanesConfig {
    pub unfocused_opacity: Percentage,
    pub unfocused_fill: Option<Rgb>,
    pub divider_color: Option<Rgb>,
    pub divider_width: f32,
}

impl Default for PanesConfig {
    fn default() -> Self {
        Self {
            unfocused_opacity: Percentage::new(0.85),
            unfocused_fill: None,
            divider_color: None,
            divider_width: 1.,
        }
    }
}
