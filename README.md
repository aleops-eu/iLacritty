<p align="center"><img width="160" alt="iLacritty" src="extra/logo/ilacritty/ilacritty.png"></p>

# iLacritty

iLacritty is a macOS-only fork of [Alacritty](https://github.com/alacritty/alacritty)
that adds split panes and its own tab bar in the window titlebar, so it can be
used without tmux or the native macOS tabs.

It is not affiliated with or endorsed by the Alacritty project.

## Features

- Split panes, each with its own shell, resizable with the keyboard or by
  dragging the divider, with zoom of a single pane.
- Tabs drawn by iLacritty in the titlebar row next to the window buttons. Each
  tab keeps its own pane layout.
- Everything else is plain Alacritty: same configuration file
  (`~/.config/alacritty/alacritty.toml`), same OpenGL renderer and performance.

## Key bindings

| Keys | Action |
| --- | --- |
| `Cmd+D` / `Cmd+Shift+D` | Split right / down |
| `Cmd+[` / `Cmd+]` | Previous / next pane |
| `Cmd+Option+Arrows` | Focus pane in that direction |
| `Cmd+Control+Arrows` | Resize pane |
| `Cmd+Control+=` | Equalize panes |
| `Cmd+Shift+Enter` | Zoom pane (a `⤢` mark shows on the tab while other panes are hidden) |
| `Cmd+T` | New tab |
| `Cmd+Shift+[` / `Cmd+Shift+]` | Previous / next tab |
| `Cmd+1` … `Cmd+9` | Select tab |

The new actions can be bound like any other Alacritty action: `SplitRight`,
`SplitDown`, `SplitLeft`, `SplitUp`, `FocusNextPane`, `FocusPreviousPane`,
`FocusPaneLeft/Right/Up/Down`, `ResizePaneLeft/Right/Up/Down`, `EqualizePanes`,
`TogglePaneZoom`.

## Configuration

```toml
[window]
titlebar_tabs = true            # draw tabs in the titlebar
titlebar_tabs_font_size = 12    # default: 80% of font.size

[panes]
unfocused_opacity = 0.85
unfocused_fill = "#000000"      # default: background color
divider_color = "#444444"
divider_width = 1
split_inherit_working_directory = true
tab_inherit_working_directory = true
```

## Install

Download `iLacritty.dmg` from the
[releases page](https://github.com/aleops-eu/iLacritty/releases) and drag
iLacritty to Applications. Releases are signed and notarized.

## Build

```sh
make app            # target/release/osx/iLacritty.app
make app-universal  # arm64 + x86_64
```

## License

iLacritty is distributed under the same terms as Alacritty: the `alacritty`
crate under the [Apache License 2.0](LICENSE-APACHE), the library crates under
Apache 2.0 or [MIT](LICENSE-MIT). Original code © the Alacritty contributors;
changes in this fork are listed in the git history.
