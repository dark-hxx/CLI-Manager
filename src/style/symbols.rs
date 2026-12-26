use super::{Theme, icon};
use gpui::Svg;

#[derive(Clone, Copy)]
pub struct Symbol(&'static str, &'static str, u32, u32);

include!("../../assets/symbols.rs");

impl Symbol {
    pub fn classic(self, path: &'static str) -> Self {
        Self(path, self.1, self.2, self.3)
    }

    pub fn path(self, theme: Theme) -> &'static str {
        if theme.classic { self.0 } else { self.1 }
    }

    pub fn color(self, theme: Theme) -> u32 {
        if theme.classic {
            theme.sub
        } else if theme.light_surface() {
            self.3
        } else {
            self.2
        }
    }
}

impl Theme {
    pub fn symbol(self, symbol: Symbol, size: f32) -> Svg {
        self.status(symbol, size, symbol.color(self))
    }

    pub fn status(self, symbol: Symbol, size: f32, color: u32) -> Svg {
        icon(symbol.path(self), size, color)
    }

    pub fn home(self, path: &'static str, size: f32, color: u32) -> Svg {
        let symbol = match path {
            "Activity" => REPLAY,
            "ArrowLeftRight" => PROVIDERS,
            "BarChart3" => STATS,
            "Check" => return self.status(CHECK, size, color),
            "CircleStop" => return self.status(STOP, size, color),
            "Cloud" => return self.status(CLOUD, size, color),
            "Link2" => return self.status(LINK, size, color),
            "Filter" => return self.status(FILTER, size, color),
            "Minus" => return self.status(MINUS, size, color),
            "X" => return self.status(X, size, color),
            "ChevronDown" => DOWN,
            "ChevronRight" => RIGHT_ARROW,
            "Copy" => COPY,
            "Crosshair" => LOCATE,
            "Cpu" => CPU,
            "Folder" => FILES,
            "Terminal" => TERMINAL,
            "TerminalSquare" => LAUNCH,
            "FileCode" => CODE_FILE,
            "FolderOpen" => OPEN_FOLDER,
            "FolderPlus" => ADD_FOLDER,
            "GitBranch" => GIT,
            "Handshake" => PARTNERS,
            "History" | "ListClockIcon" => HISTORY,
            "Maximize2" => EXPAND,
            "Minimize2" => SHRINK,
            "Palette" => PALETTE,
            "Pencil" => EDIT,
            "Pin" => PIN,
            "Play" => PLAY,
            "Plus" => ADD,
            "Puzzle" => PUZZLE,
            "Settings" => SETTINGS,
            "SquareSplitHorizontal" => SPLIT_X,
            "SquareSplitVertical" => SPLIT_Y,
            "Trash2" => DELETE,
            "Undo2" => UNDO,
            "Layers" => LAYERS,
            "PanelLeft" => LEFT,
            "Ellipsis" => MORE,
            "Command" => COMMAND,
            "Search" => SEARCH,
            "Sparkles" => STARS,
            "EyeOff" => EYE_OFF,
            "Bot" => BOT,
            "KeyRound" => KEY,
            "Database" => DATA,
            _ => return icon(path, size, color),
        };
        if self.classic {
            self.status(symbol, size, color)
        } else {
            self.symbol(symbol, size)
        }
    }

    pub fn tree_icon(self, path: &'static str, size: f32, color: u32) -> Svg {
        let key = match path {
            _ if self.classic => path,
            "Play" => "tree/Play",
            "Pin" => "tree/Pin",
            "ChevronRight" => "tree/ChevronRight",
            "Plus" => "tree/Plus",
            _ => path,
        };
        icon(key, size, color)
    }
}

#[test]
fn titlebar_and_navigation_switch_artwork_with_theme() {
    use gpui::AssetSource;
    let dark = Theme::new(false);
    let light = Theme::new(true);
    let classic = Theme {
        classic: true,
        ..dark
    };
    for glyph in [
        MINUS, SQUARE, RESTORE, X, MORE, GENERAL, ABOUT, BOOK, NEW, FILES, GIT,
    ] {
        assert_ne!(glyph.path(dark), glyph.path(classic));
        assert_eq!(glyph.path(dark), glyph.path(light));
        assert_ne!(glyph.color(dark), glyph.color(light));
        assert_eq!(glyph.color(classic), classic.sub);
        for theme in [classic, dark] {
            assert!(
                crate::artwork::Artwork
                    .load(glyph.path(theme))
                    .unwrap()
                    .is_some()
            );
        }
    }
    assert!(crate::artwork::Artwork.load("Github").unwrap().is_some());
}
