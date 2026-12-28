<p align="center"><img width="160" alt="iLacritty" src="extra/logo/ilacritty/ilacritty.png"></p>

<h1 align="center">iLacritty</h1>

<p align="center">
A macOS build of <a href="https://github.com/alacritty/alacritty">Alacritty</a> with split panes and its own tab bar in the titlebar.<br>
Same config file, same GPU renderer, no tmux needed.
</p>

<p align="center"><img alt="iLacritty demo" src="docs/demo.gif" width="900"></p>

<p align="center"><a href="docs/demo.mp4">Full-resolution video</a> ·
<a href="https://github.com/aleops-eu/iLacritty/releases/latest">Download</a></p>

iLacritty is not affiliated with or endorsed by the Alacritty project.

## What iLacritty adds to Alacritty

| | Alacritty | iLacritty |
| --- | --- | --- |
| Split panes | – (needs tmux/zellij) | Built in: split right/down, keyboard and mouse resize, zoom |
| Tabs | Native macOS tabs | Own tab bar in the titlebar row, next to the window buttons |
| Tabs and panes | – | Every tab has its own pane layout |
| Working directory | New window inherits cwd | Separate options for splits and tabs |
| Mouse wheel | Scrolls the terminal | Scrolls the pane under the cursor, focus stays where it was |
| Line selection | Copies leading and trailing spaces and a final newline | Copies from the first to the last character, shared indent removed, no final newline |
| Build | Unsigned DMG | Separate Apple Silicon and Intel builds, stripped, signed and notarized |

### Split panes

- Each pane runs its own shell and starts in the directory of the pane it was split from.
- Inactive panes are slightly dimmed; dividers can be dragged with the mouse.
- `Cmd+Shift+Enter` zooms a pane to the whole tab; the tab shows `⤢` while other panes are hidden.
- Clicking an inactive pane focuses it without sending the click to the program inside.
- Focus in/out reports go to the right pane, so editors and TUIs see focus changes per pane.

### Titlebar tabs

- The macOS titlebar becomes transparent and iLacritty draws the tabs itself: no grey tab strip,
  one row with the window buttons and tabs.
- Hover a tab to get `×`, middle-click closes a tab, `+` opens a new one.
- Drag a tab left or right to reorder tabs.
- The empty part of the bar drags the window; double-click zooms or minimizes it according to the
  system setting.
- Tab labels follow the title of the focused pane and use a smaller font than the terminal.

### Selection

Shift-click selection works over programs that capture the mouse, like Claude Code or vim. Line
selections (triple-click, or Shift+double-click in mouse-capturing programs) skip the padding such
programs draw around text, so copied lines have no leading or trailing spaces and no final newline.

## Key bindings

| Keys | Action |
| --- | --- |
| `Cmd+D` / `Cmd+Shift+D` | Split right / down |
| `Cmd+[` / `Cmd+]` | Previous / next pane |
| `Cmd+Option+Arrows` | Focus the pane in that direction |
| `Cmd+Control+Arrows` | Resize the pane |
| `Cmd+Control+=` | Make all panes equal |
| `Cmd+Shift+Enter` | Zoom the pane |
| `Cmd+T` | New tab |
| `Cmd+Shift+[` / `Cmd+Shift+]` | Previous / next tab |
| `Cmd+1` … `Cmd+9` | Go to tab |
| `Cmd+Shift+Option+[` / `Cmd+Shift+Option+]` | Move the tab left / right |
| `Cmd+W` | Close the tab |
| `Cmd+Shift+W` or `exit` | Close the pane; the last pane closes the tab |

Closing a tab or pane asks for confirmation when something other than the shell is running in it.

The new actions can be bound like any other Alacritty action: `SplitRight`, `SplitDown`,
`SplitLeft`, `SplitUp`, `FocusNextPane`, `FocusPreviousPane`, `FocusPaneLeft`, `FocusPaneRight`,
`FocusPaneUp`, `FocusPaneDown`, `ResizePaneLeft`, `ResizePaneRight`, `ResizePaneUp`,
`ResizePaneDown`, `EqualizePanes`, `TogglePaneZoom`, `ClosePane`, `CloseTab`, `MoveTabLeft`,
`MoveTabRight`.

## Configuration

iLacritty reads the regular `~/.config/alacritty/alacritty.toml`. Options it adds:

```toml
[window]
titlebar_tabs = true            # draw tabs in the titlebar (off by default)
titlebar_tabs_font_size = 12    # default: 80% of font.size

[panes]
unfocused_opacity = 0.85        # how much inactive panes are dimmed
unfocused_fill = "#000000"      # dimming color, default: background
divider_color = "#444444"       # default: foreground at 25%
divider_width = 1
split_inherit_working_directory = true   # new split starts in the current pane's directory
tab_inherit_working_directory = true     # false: new tabs start in general.working_directory
```

## Install

Download the DMG for your Mac from the
[releases page](https://github.com/aleops-eu/iLacritty/releases/latest):
`iLacritty-arm64.dmg` for Apple Silicon, `iLacritty-x86_64.dmg` for Intel. Drag iLacritty to
Applications. It can be installed next to Alacritty.

## Build

```sh
make app            # target/release/osx/iLacritty.app for this Mac
make app-arm64      # Apple Silicon
make app-x86_64     # Intel
make app-universal  # both in one app
```

Every push to `master` is built, signed and notarized by GitHub Actions. To release, bump
`ILACRITTY_VERSION`, push it to `master` and push the matching `v*` tag: the DMG of that commit's
`master` build is published as the release.

## License

iLacritty is distributed under the same terms as Alacritty: the `alacritty` crate under the
[Apache License 2.0](LICENSE-APACHE), the library crates under Apache 2.0 or [MIT](LICENSE-MIT).
Original code © the Alacritty contributors; changes in this fork are in the git history.
