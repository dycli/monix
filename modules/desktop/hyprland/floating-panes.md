# Floating panes

Super+Alt+A enables floating panes on the current workspace. Existing windows
start in the full frame. New windows use the most recently focused window's
frame, taking the opposite half when it is empty. Hidden and pinned windows
are excluded. Selecting hy3 (Super+A), scrolling (Super+Shift+A), or dwindle
(Super+Ctrl+A) clears floating panes across all enabled workspaces and tiles
their windows again.

Outside floating panes, floating a tiled window (via Super+Shift+F, the
titlebar button, dragging, or trackpad pinch-out) hooks `window.update_state`
(and `window.update_rules`) and immediately resizes it to a square sized to
60% of the monitor's usable height (clamped to usable width on portrait),
centered on screen. Windows that open natively floating are centered inside
the usable area and capped to that square so smaller dialogs stay compact
while oversized windows never spawn off-screen. Untitled XWayland popups
(such as Steam dropdown menus) and Steam notification toasts are left where
the client opens them.

Frames use the monitor's logical dimensions and reserved bar space, with a
12-pixel outer margin and gutter: `full`, `left`, `right`, and the four
quarters (`tl`, `tr`, `bl`, `br`). Full-width top/bottom splits are omitted.
Panes are derived from rectangles with at least 80% mutual overlap. No window
membership list is retained.

| Keys | Floating panes | Tiling layouts |
| --- | --- | --- |
| Super+Left/Right, Super+H/L | Left / right half | Move window left / right |
| Super+Up, Super+K | Upper quarter from a left/right half or lower quarter; otherwise full | Move window up |
| Super+Down, Super+J | Lower quarter from a left/right half or upper quarter; restore from full | Move window down |
| Super+Shift+Arrows / H/J/K/L | Focus left/down/up/right | Focus left/down/up/right |
| Super+Tab / Shift+Tab | Next / previous pane; rotate stack if only one pane | Next / previous workspace window |
| Super+grave / Shift+grave | Next / previous window in current stack | Next / previous tab, group, or column stack |
| Super+M | Toggle full frame ↔ previous frame (or centered default) | Maximize (keep bar) / toggle full column width |
| Super+G | Stack onto previous pane's frame (or unstack opposite) | Toggle tab / native group |
| Super+[ / ] | Stack onto left / right neighbor pane (or pop to left / right half) | Consume/expel or move into/out of neighbor group |

Pane order follows Calmarchy: displays top to bottom, then left to right;
within a display, left to right, then top to bottom. Cycling stays within the
current workspace. Each pane selects its most recently focused member. Stack
rotation uses stable address order so repeated forward and backward steps
remain reversible despite changes to focus history.

Reference: https://github.com/bradgessler/calmarchy (omarchy-snap,
omarchy-panel-place, omarchy-pane-cycle and omarchy-stack-cycle).
