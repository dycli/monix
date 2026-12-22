-- Calmarchy's fixed frames leave room for bars and a 12-pixel gutter.
local enabled = {}
local was_floating = {}
local prev_frame = {}
local gap = 12
floating_panes = {}

-- Untitled XWayland windows (such as Steam's dropdown menus and tooltips) and
-- Steam notification toasts are positioned by the client at an anchor point
-- and must not be moved or tiled.
local function is_popup(window)
  if window.class == "" then return true end
  if window.xwayland then
    local title = window.title or ""
    if title == "" or title:match("^notificationtoasts_") then return true end
  end
  return false
end

local function windows(workspace)
  local result = {}
  for _, window in ipairs(hl.get_windows({ workspace = workspace, mapped = true })) do
    if not window.hidden and not window.pinned and not is_popup(window) then table.insert(result, window) end
  end
  table.sort(result, function(a, b) return a.focus_history_id < b.focus_history_id end)
  return result
end

local function monitor_logical_size(monitor)
  local s = monitor.mode
  local scale = (monitor.scale and monitor.scale > 0) and monitor.scale or 1
  local w = math.floor(s.width / scale + 0.5)
  local h = math.floor(s.height / scale + 0.5)
  if monitor.transform == 1 or monitor.transform == 3 or monitor.transform == 5 or monitor.transform == 7 then
    w, h = h, w
  end
  return w, h
end

local function frames(monitor)
  local r, p = monitor.reserved, monitor.position
  local mw, mh = monitor_logical_size(monitor)
  local x, y = p.x + r.left + gap, p.y + r.top + gap
  local w, h = mw - r.left - r.right - 2 * gap, mh - r.top - r.bottom - 2 * gap
  local cw, ch = math.floor((w - gap) / 2), math.floor((h - gap) / 2)
  local right, bottom = x + cw + gap, y + ch + gap
  return {
    full = {x, y, w, h}, left = {x, y, cw, h}, right = {right, y, w - cw - gap, h},
    tl = {x, y, cw, ch}, tr = {right, y, w - cw - gap, ch},
    bl = {x, bottom, cw, h - ch - gap}, br = {right, bottom, w - cw - gap, h - ch - gap},
  }
end

local function rectangle(window)
  return {window.at.x, window.at.y, window.size.x, window.size.y}
end

local function frame_name(window)
  local rect = rectangle(window)
  for name, frame in pairs(frames(window.monitor)) do
    local matches = true
    for i = 1, 4 do if math.abs(rect[i] - frame[i]) > 6 then matches = false end end
    if matches then return name end
  end
end

local function overlap(a, b)
  return math.max(0, math.min(a[1] + a[3], b[1] + b[3]) - math.max(a[1], b[1]))
    * math.max(0, math.min(a[2] + a[4], b[2] + b[4]) - math.max(a[2], b[2]))
end

local function set_rect(window, rect)
  hl.dispatch(hl.dsp.window.fullscreen({action = "unset", window = window}))
  hl.dispatch(hl.dsp.window.float({action = "enable", window = window}))
  hl.dispatch(hl.dsp.window.resize({x = rect[3], y = rect[4], relative = false, window = window}))
  hl.dispatch(hl.dsp.window.move({x = rect[1], y = rect[2], relative = false, window = window}))
end

local function snap(window, name)
  local f = frames(window.monitor)[name]
  if not f then return end
  if name == "full" then
    local cur = frame_name(window)
    if cur ~= "full" then
      prev_frame[window.address] = { name = cur, rect = rectangle(window) }
    end
  end
  set_rect(window, f)
end

-- Places a floating window at a predictable centered size inside the monitor's
-- usable area (respecting bar reservations) so floating windows never start
-- off-screen. When force_size is true (tiled -> floating), resets to a square
-- sized to 60% of the usable height (clamped to usable width on portrait);
-- when false (opened floating), keeps smaller dialogs compact and caps huge ones.
local function default_float(window, force_size)
  if not window or not window.monitor or window.hidden or window.pinned or is_popup(window) then return end
  local m = window.monitor
  local r, p = m.reserved, m.position
  local mw, mh = monitor_logical_size(m)
  local x0, y0 = p.x + r.left + gap, p.y + r.top + gap
  local uw, uh = mw - r.left - r.right - 2 * gap, mh - r.top - r.bottom - 2 * gap
  local side = math.min(math.floor(uh * 0.60), uw)
  local dw, dh = side, side
  local w, h = dw, dh
  if not force_size and window.size.x > 0 and window.size.y > 0 then
    w = math.min(window.size.x, dw)
    h = math.min(window.size.y, dh)
  end
  local x = x0 + math.floor((uw - w) / 2)
  local y = y0 + math.floor((uh - h) / 2)
  hl.dispatch(hl.dsp.window.resize({x = w, y = h, relative = false, window = window}))
  hl.dispatch(hl.dsp.window.move({x = x, y = y, relative = false, window = window}))
end

function floating_panes.toggle_float()
  local win = hl.get_active_window()
  if not win then return end
  local was_float = win.floating
  hl.dispatch(hl.dsp.window.float({ window = win }))
  if not was_float then
    was_floating[win.address] = true
    if not (win.workspace and enabled[win.workspace.addressable_name]) then
      default_float(win, true)
    end
  else
    was_floating[win.address] = false
  end
end

local function restore_from_full(window)
  local prev = prev_frame[window.address]
  prev_frame[window.address] = nil
  if prev and prev.name and prev.name ~= "full" then
    snap(window, prev.name)
  elseif prev and prev.rect then
    set_rect(window, prev.rect)
  else
    default_float(window, true)
  end
end

local function build_panes(workspace, active)
  local panes, current = {}, nil
  for _, window in ipairs(windows(workspace)) do
    local rect, pane = rectangle(window), nil
    for _, candidate in ipairs(panes) do
      -- Both rectangles must be substantially shared; a half is not a full pane.
      local area = overlap(rect, candidate.rect)
      if area >= 0.8 * math.max(rect[3] * rect[4], candidate.rect[3] * candidate.rect[4]) then
        pane = candidate; break
      end
    end
    if not pane then
      pane = {rect = rect, members = {}, monitor = window.monitor}
      table.insert(panes, pane)
    end
    table.insert(pane.members, window)
    if window == active then current = pane end
  end
  return panes, current
end

local function place(window)
  local previous
  local others = windows(window.workspace)
  for _, candidate in ipairs(others) do
    if candidate ~= window and candidate.monitor == window.monitor then previous = candidate; break end
  end
  local name = previous and frame_name(previous) or "full"
  name = name or "full"
  local opposite = ({left = "right", right = "left"})[name]
  if opposite then
    local f, occupied = frames(window.monitor)[opposite], false
    for _, candidate in ipairs(others) do
      if candidate ~= window and overlap(rectangle(candidate), f) > 0.1 * f[3] * f[4] then occupied = true end
    end
    if not occupied then name = opposite end
  end
  snap(window, name)
end

function floating_panes.active()
  local workspace = hl.get_active_workspace()
  return workspace and enabled[workspace.addressable_name] == true
end

function floating_panes.enable()
  local workspace = hl.get_active_workspace()
  if not workspace then return end
  enabled[workspace.addressable_name] = true
  -- Leave scrolling's visual profile when entering a floating workspace.
  hl.config({general = {layout = "dwindle"}})
  for _, window in ipairs(windows(workspace)) do
    snap(window, "full")
    prev_frame[window.address] = nil
  end
end

function floating_panes.tile(layout)
  for _, workspace in ipairs(hl.get_workspaces()) do
    if enabled[workspace.addressable_name] then
      enabled[workspace.addressable_name] = nil
      for _, window in ipairs(windows(workspace)) do
        hl.dispatch(hl.dsp.window.float({action = "disable", window = window}))
      end
    end
  end
  enabled = {}
  prev_frame = {}
  hl.config({general = {layout = layout}})
end

function floating_panes.snap(name)
  local window = hl.get_active_window()
  if window then snap(window, name) end
end

function floating_panes.move(direction)
  local window = hl.get_active_window()
  if not window then return end
  local name = frame_name(window)
  if direction == "l" then
    snap(window, "left")
  elseif direction == "r" then
    snap(window, "right")
  elseif direction == "u" then
    if name == "left" or name == "bl" then
      snap(window, "tl")
    elseif name == "right" or name == "br" then
      snap(window, "tr")
    else
      snap(window, "full")
    end
  elseif direction == "d" then
    if name == "left" or name == "tl" then
      snap(window, "bl")
    elseif name == "right" or name == "tr" then
      snap(window, "br")
    elseif name == "full" then
      restore_from_full(window)
    elseif name ~= "bl" and name ~= "br" then
      default_float(window, true)
    end
  end
end

function floating_panes.toggle_maximize()
  local window = hl.get_active_window()
  if not window then return end
  if frame_name(window) == "full" then
    restore_from_full(window)
  else
    snap(window, "full")
  end
end

function floating_panes.stack_with_previous()
  local active = hl.get_active_window()
  if not active or not active.workspace then return end
  local active_rect = rectangle(active)
  local active_area = active_rect[3] * active_rect[4]
  local has_other = false
  for _, candidate in ipairs(windows(active.workspace)) do
    if candidate ~= active and candidate.monitor == active.monitor then
      has_other = true
      local cand_rect = rectangle(candidate)
      local area = overlap(active_rect, cand_rect)
      if area < 0.8 * math.max(active_area, cand_rect[3] * cand_rect[4]) then
        local target_name = frame_name(candidate)
        if target_name then snap(active, target_name) else set_rect(active, cand_rect) end
        return
      end
    end
  end
  if has_other then
    local name = frame_name(active)
    if name == "left" or name == "tl" or name == "bl" then
      snap(active, "right")
    elseif name == "right" or name == "tr" or name == "br" then
      snap(active, "left")
    end
  end
end

function floating_panes.stack_direction(direction)
  local active = hl.get_active_window()
  if not active or not active.workspace then return end
  local panes, current = build_panes(active.workspace, active)
  if not current then return end
  local cx = current.rect[1] + current.rect[3] / 2
  local best, best_dist = nil, math.huge
  for _, pane in ipairs(panes) do
    if pane ~= current and pane.monitor == active.monitor then
      local px = pane.rect[1] + pane.rect[3] / 2
      local delta = direction == "l" and (cx - px) or (px - cx)
      if delta > 8 and delta < best_dist then
        best, best_dist = pane, delta
      end
    end
  end
  if best then
    local target_name = frame_name(best.members[1])
    if target_name then snap(active, target_name) else set_rect(active, best.rect) end
  else
    snap(active, direction == "l" and "left" or "right")
  end
end

local function focus(window)
  hl.dispatch(hl.dsp.focus({window = window}))
  hl.dispatch(hl.dsp.window.bring_to_top())
end

function floating_panes.cycle(next, stack_only)
  local active = hl.get_active_window()
  if not active then return end
  local panes, current = build_panes(active.workspace, active)
  if not current then return end
  if stack_only or #panes == 1 then
    -- Focus history changes on every selection, so rotate by stable address.
    table.sort(current.members, function(a, b) return a.address < b.address end)
    for i, window in ipairs(current.members) do
      if window == active then focus(current.members[(i - 1 + (next and 1 or -1)) % #current.members + 1]); return end
    end
  else
    table.sort(panes, function(a, b)
      local ap, bp = a.monitor.position, b.monitor.position
      if ap.y ~= bp.y then return ap.y < bp.y end
      if ap.x ~= bp.x then return ap.x < bp.x end
      if a.rect[1] ~= b.rect[1] then return a.rect[1] < b.rect[1] end
      return a.rect[2] < b.rect[2]
    end)
    for i, pane in ipairs(panes) do
      if pane == current then focus(panes[(i - 1 + (next and 1 or -1)) % #panes + 1].members[1]); return end
    end
  end
end

for _, window in ipairs(hl.get_windows({ mapped = true })) do
  was_floating[window.address] = window.floating
end

hl.on("window.open", function(window)
  was_floating[window.address] = window.floating
  if is_popup(window) then return end
  if window.workspace and enabled[window.workspace.addressable_name] and not window.pinned then
    place(window)
  elseif window.floating then
    default_float(window, false)
  end
end)

hl.on("window.update_state", function(window, changes)
  if not window then return end
  local prev = was_floating[window.address]
  local is_float = window.floating
  if changes and changes.float ~= nil then
    is_float = changes.float == true
  elseif changes and changes.floating ~= nil then
    is_float = changes.floating == true
  end
  was_floating[window.address] = is_float
  if prev ~= true and is_float then
    if not (window.workspace and enabled[window.workspace.addressable_name]) then
      default_float(window, true)
    end
  end
end)

hl.on("window.update_rules", function(window)
  if not window then return end
  local prev = was_floating[window.address]
  was_floating[window.address] = window.floating
  if prev == false and window.floating then
    if not (window.workspace and enabled[window.workspace.addressable_name]) then
      default_float(window, true)
    end
  end
end)

hl.on("window.close", function(window)
  if window then
    was_floating[window.address] = nil
    prev_frame[window.address] = nil
  end
end)

hl.on("window.destroy", function(window)
  if window then
    was_floating[window.address] = nil
    prev_frame[window.address] = nil
  end
end)
