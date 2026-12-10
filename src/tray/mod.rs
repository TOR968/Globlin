use std::path::PathBuf;

use tray_icon::menu::MenuItem;
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

use crate::icon::{self, IconState, Look};
use crate::platform;
use crate::queue;
use crate::Result;

mod menu;

pub use menu::{
    approve_id, close_update_id, dismiss_id, headline, ignore_id, key_of, remove_id, source_id,
    target_key, update_id, verdict, Action, SelfUpdate, View,
};

pub struct Tray {
    icon: TrayIcon,
    header: MenuItem,
    rows: Vec<(usize, MenuItem)>,
    look: Look,
}

impl Tray {
    pub fn new(monochrome: bool) -> Result<Self> {
        let view = View {
            packages: &[],
            activity: None,
            queue: &queue::IDLE,
            approvals: &[],
            in_use: &[],
            autostart: false,
            self_update: SelfUpdate::Own {
                release: None,
                auto_update: false,
                log: false,
            },
            pending_restart: None,
            frame: 0,
            elapsed: std::time::Duration::ZERO,
        };
        let built = menu::build(&view)?;
        let look = look_for(monochrome);
        let first = icon::tray(IconState::Busy, 0, 0.0, look)?;
        let builder = TrayIconBuilder::new()
            .with_tooltip(menu::headline(&view))
            .with_menu(Box::new(built.menu))
            .with_menu_on_left_click(false)
            .with_temp_dir_path(icon_frame_dir());
        #[cfg(target_os = "macos")]
        let builder = if monochrome {
            builder.with_icon_templated(first)
        } else {
            builder.with_icon(first)
        };
        #[cfg(not(target_os = "macos"))]
        let builder = builder.with_icon(first);
        let icon = builder.build()?;
        Ok(Self {
            icon,
            header: built.header,
            rows: built.rows,
            look,
        })
    }

    pub fn render(
        &mut self,
        view: &View,
        state: IconState,
        level: f32,
        monochrome: bool,
    ) -> Result<()> {
        let built = menu::build(view)?;
        self.icon.set_menu(Some(Box::new(built.menu)));
        self.header = built.header;
        self.rows = built.rows;
        self.icon.set_tooltip(Some(menu::headline(view)))?;
        self.look = look_for(monochrome);
        self.show(icon::tray(state, view.frame, level, self.look)?)
    }

    pub fn animate(&mut self, view: &View, level: f32) -> Result<()> {
        self.header.set_text(menu::headline(view));
        for (position, row) in &self.rows {
            if let Some(text) = menu::batch_row_text(view, *position) {
                row.set_text(text);
            }
        }
        self.show(icon::tray(IconState::Busy, view.frame, level, self.look)?)
    }

    fn show(&self, icon: Icon) -> Result<()> {
        #[cfg(target_os = "macos")]
        if matches!(self.look, Look::Mono(_)) {
            self.icon.set_icon_templated(Some(icon))?;
            return Ok(());
        }
        self.icon.set_icon(Some(icon))?;
        Ok(())
    }
}

fn look_for(monochrome: bool) -> Look {
    icon::look(monochrome, monochrome && platform::tray_is_light())
}

fn icon_frame_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|dir| !dir.is_empty())
        .map_or_else(platform::data_dir, PathBuf::from)
        .join("tray-icon")
}
