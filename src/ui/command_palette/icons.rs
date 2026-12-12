use crate::app::command_palette::catalog::Command;
use crate::ui::components::settings_ui::SettingsIcon;

pub(super) fn command_icon(command: Command) -> SettingsIcon {
    match command {
        Command::NewTab => SettingsIcon::Tabs,
        Command::CloseTab => SettingsIcon::Close,
        Command::ReopenTab => SettingsIcon::Clock,
        Command::Back => SettingsIcon::Back,
        Command::Forward => SettingsIcon::Forward,
        Command::Up => SettingsIcon::Up,
        Command::Refresh => SettingsIcon::Refresh,
        Command::Address => SettingsIcon::Rename,
        Command::Grid => SettingsIcon::Grid,
        Command::Details => SettingsIcon::Table,
        Command::Columns => SettingsIcon::Columns,
        Command::Miller => SettingsIcon::Miller,
        Command::NextView => SettingsIcon::Forward,
        Command::PreviousView => SettingsIcon::Back,
        Command::Preview => SettingsIcon::Info,
        Command::Sidebar => SettingsIcon::Sidebar,
        Command::DualPanel => SettingsIcon::DualPanel,
        Command::GlobalSearch => SettingsIcon::SearchComputer,
        Command::SelectAll => SettingsIcon::SelectAll,
        Command::ClearSelection => SettingsIcon::SelectNone,
        Command::InvertSelection => SettingsIcon::InvertSelection,
        Command::CreateFolder => SettingsIcon::FolderNew,
        Command::Rename => SettingsIcon::Rename,
        Command::Properties => SettingsIcon::Sliders,
        Command::Settings => SettingsIcon::Settings,
        Command::PreviewSelected => SettingsIcon::Eye,
        Command::Copy => SettingsIcon::Copy,
        Command::Cut => SettingsIcon::Cut,
        Command::Paste => SettingsIcon::Clipboard,
        Command::Delete => SettingsIcon::Delete,
        Command::DiskAnalysis => SettingsIcon::DiskAnalysis,
    }
}
