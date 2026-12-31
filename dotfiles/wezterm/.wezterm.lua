-- version: wezterm 5bd1a6af (2026-12-23)
-- notes:
--   - no example config file
--   - dark/light auto-switching

local wezterm = require 'wezterm'
local act = wezterm.action
local config = wezterm.config_builder()

-- Platform
-- source ~/.config/wezterm.sh in shell config (eg ~/.bashrc) for cwd tabs & command status
-- uses OSC 7/133 sequences supported by most terminals & fails silently if wezterm is missing
-- https://github.com/wezterm/wezterm/blob/main/assets/shell-integration/wezterm.sh
-- https://wezterm.org/config/lua/wezterm/target_triple.html
if wezterm.target_triple == 'x86_64-unknown-linux-gnu' then
  config.integrated_title_button_style = 'Gnome'
elseif wezterm.target_triple == 'x86_64-pc-windows-msvc' then
  config.default_domain = 'WSL:Ubuntu'
elseif wezterm.target_triple == 'aarch64-apple-darwin' then
  -- left Option for terminal shortcuts; right Option for accents
  -- https://wezterm.org/config/keyboard-concepts.html
  config.send_composed_key_when_left_alt_is_pressed = false
  config.send_composed_key_when_right_alt_is_pressed = true
end

-- Window
-- https://wezterm.org/config/appearance.html
-- start with large cols & rows so fastfetch doesn't render in 80x24 with garbled text on startup
config.initial_cols = 192 -- default: 80
config.initial_rows = 48 -- default: 24
config.window_background_opacity = 0.80 -- default: 1.0
config.window_decorations = 'INTEGRATED_BUTTONS | RESIZE' -- default: 'TITLE | RESIZE'
config.adjust_window_size_when_changing_font_size = false -- default: nil

-- Appearance
config.font_size = 14.0 -- default: 12.0
local font = 'GeistMono'
local font_patterns = {
  wezterm.home_dir .. '/Library/Fonts/*' .. font .. '*.*',
  '/Library/Fonts/*' .. font .. '*.*',
  '/usr/share/fonts/' .. font .. '/*',
}
for _, pattern in ipairs(font_patterns) do
  if #wezterm.glob(pattern) > 0 then
    config.font = wezterm.font(font .. ' Nerd Font')
    break
  end
end
local appearance = wezterm.gui and wezterm.gui.get_appearance() or 'Dark' -- default: 'Dark'
config.color_scheme = appearance:find('Dark') and 'Catppuccin Mocha' or 'Catppuccin Latte'
local scheme = wezterm.color.get_builtin_schemes()[config.color_scheme]
local tab_bar = scheme.tab_bar or {}
local _, _, bg_lightness = wezterm.color.parse(scheme.background):hsla()
local is_dark = bg_lightness < 0.5
local bar_bg = is_dark and scheme.background or (tab_bar.background or scheme.background)
-- keep active tab visually lighter than the bar on both dark & light themes
local active_bg = is_dark and scheme.ansi[1] or scheme.background
local hover_bg = (tab_bar.inactive_tab and tab_bar.inactive_tab.bg_color) or scheme.ansi[1]
local muted_fg = scheme.brights[8]

-- Cursor
-- https://wezterm.org/config/lua/config/default_cursor_style.html
config.default_cursor_style = 'BlinkingBlock' -- default: 'SteadyBlock'
config.cursor_blink_ease_in = 'Constant' -- default: 'Linear'
config.cursor_blink_ease_out = 'Constant' -- default: 'Linear'

-- Tab Bar
-- https://wezterm.org/config/appearance.html#tab-bar
config.show_tab_index_in_tab_bar = false -- default: true
config.show_close_tab_button_in_tabs = false -- default: true
config.window_frame = {
  font = config.font,
  font_size = config.font_size,
  active_titlebar_bg = bar_bg,
  inactive_titlebar_bg = bar_bg,
}
config.colors = {
  tab_bar = {
    background = bar_bg,
    active_tab = { bg_color = active_bg, fg_color = scheme.foreground, intensity = 'Bold' },
    inactive_tab = { bg_color = bar_bg, fg_color = muted_fg },
    inactive_tab_hover = { bg_color = hover_bg, fg_color = scheme.foreground },
    new_tab = { bg_color = bar_bg, fg_color = muted_fg },
    new_tab_hover = { bg_color = hover_bg, fg_color = scheme.foreground },
  },
}

-- Event Handlers
-- https://wezterm.org/config/lua/window-events/format-tab-title.html
local title_min_width = 22 -- 24 with padding
local title_max_width = 30 -- 32 with padding
wezterm.on('format-tab-title', function(tab)
  local title = (tab.tab_title or ''):match('^%s*(.-)%s*$')
  if title == '' then
    title = (tab.active_pane.title or ''):match('^%s*(.-)%s*$')
  end
  -- fall back to the running process name if empty
  if title == '' then
    title = (tab.active_pane.foreground_process_name or ''):gsub('.*[/\\]', '')
  end
  local width = wezterm.column_width(title)
  if width > title_max_width then
    title = wezterm.truncate_right(title, title_max_width - 1) .. '…'
  elseif width < title_min_width then
    local pad = title_min_width - width
    local left_pad = math.floor(pad / 2)
    title = string.rep(' ', left_pad) .. title .. string.rep(' ', pad - left_pad)
  end
  return { { Text = ' ' .. title .. ' ' } }
end)

-- mode label
-- https://wezterm.org/config/lua/window/set_right_status.html
wezterm.on('update-status', function(window, pane)
  local mode_text = 'NORMAL'
  local mode_fg = muted_fg
  local tab = pane:tab()
  if tab then
    for _, pane_info in ipairs(tab:panes_with_info()) do
      if pane_info.is_active and pane_info.is_zoomed then
        mode_text = 'ZOOM'
        mode_fg = is_dark and scheme.ansi[4] or scheme.foreground -- yellow
        break
      end
    end
  end
  local key_table = window:active_key_table()
  if key_table == 'copy_mode' then
    mode_text = 'COPY'
    mode_fg = is_dark and scheme.ansi[6] or scheme.foreground -- magenta
  elseif key_table == 'search_mode' then
    mode_text = 'SEARCH'
    mode_fg = is_dark and scheme.ansi[5] or scheme.foreground -- blue
  end
  window:set_right_status(wezterm.format {
    { Background = { Color = bar_bg } },
    { Foreground = { Color = mode_fg } },
    { Attribute = { Intensity = 'Bold' } },
    { Text = mode_text .. '  ' },
  })
end)

-- Mouse Bindings
-- https://wezterm.org/config/mouse.html
config.mouse_bindings = {
  {
    event = { Up = { streak = 1, button = 'Left' } },
    mods = 'CTRL',
    action = act.OpenLinkAtMouseCursor,
  },
  {
    event = { Down = { streak = 1, button = 'Right' } },
    action = act.PasteFrom 'Clipboard',
  },
}

return config
