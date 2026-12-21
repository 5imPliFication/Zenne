-- name: PDF viewer
-- version: 1.0.0
-- description: Opens PDF files from your vault. Uses pdftoppm and pdfinfo (poppler-utils).
--
-- Pages are rendered by pdftoppm in the background, only while they're on screen, at the
-- resolution they're shown at. Rendered pages are cached in ~/.cache/zenne/pdf-viewer.

local MAX_JOBS = 2      -- pdftoppm processes at once
local KEEP = 4          -- pages kept in memory either side of the visible ones
local GAP = 14          -- space between pages

local View = {}
View.__index = View

local function basename(p) return p:match("([^/]+)$") or p end

-- Page count and per-page sizes (in points) from pdfinfo.
local function read_info(path)
  local out, code, err = zenne.exec("pdfinfo", { path })
  if code == nil then
    return nil, "pdfinfo isn't installed. Install poppler-utils (e.g. sudo apt install poppler-utils)."
  elseif code ~= 0 then
    return nil, "Couldn't read this PDF: " .. (err ~= "" and err or "pdfinfo failed")
  end
  local n = tonumber(out:match("Pages:%s+(%d+)")) or 0
  if n == 0 then return nil, "This PDF has no pages." end
  local pages = {}
  local detail = zenne.exec("pdfinfo", { "-f", "1", "-l", tostring(n), path }) or ""
  for i, w, h in detail:gmatch("Page%s+(%d+) size:%s+([%d%.]+) x ([%d%.]+)") do
    pages[tonumber(i)] = { w = tonumber(w), h = tonumber(h) }
  end
  for i, rot in detail:gmatch("Page%s+(%d+) rot:%s+(%d+)") do
    local p = pages[tonumber(i)]
    rot = tonumber(rot)
    if p and (rot == 90 or rot == 270) then p.w, p.h = p.h, p.w end
  end
  local fw, fh = out:match("Page size:%s+([%d%.]+) x ([%d%.]+)")
  for i = 1, n do
    pages[i] = pages[i] or { w = tonumber(fw) or 612, h = tonumber(fh) or 792 }
  end
  return pages
end

local function open(path)
  local self = setmetatable({
    path = path,
    title = basename(path),
    zoom = 1.0,
    current = 1,
    jobs = 0,
  }, View)
  local pages, err = read_info(path)
  self.pages, self.err = pages, err
  if pages then
    local st = zenne.stat(path)
    self.key = zenne.hash(path .. ":" .. (st and st.mtime or 0))
    self.cache = zenne.cache_dir()
  end
  return self
end

-- Resolution for a page shown `width` points wide, in steps so resizing doesn't re-render
-- on every frame.
local function dpi_for(page, width, ppp)
  local dpi = width * ppp / (page.w / 72)
  dpi = math.ceil(dpi / 24) * 24
  return math.max(48, math.min(dpi, 288))
end

function View:file_for(i, dpi)
  return string.format("%s/%s-p%d-%d", self.cache, self.key, i, dpi)
end

-- Make sure page i is (being) rendered at `dpi`.
function View:want(i, dpi)
  local p = self.pages[i]
  -- Already shown, being rendered, or loading at this resolution.
  if p.dpi == dpi or p.job or (p.next and p.next_dpi == dpi) then return end
  local file = self:file_for(i, dpi)
  if zenne.stat(file .. ".png") then
    p.next = zenne.load_image(file .. ".png")
    p.next_dpi = dpi
    return
  end
  if self.jobs >= MAX_JOBS then return end
  local ok, proc = pcall(zenne.spawn, {
    cmd = "pdftoppm",
    args = { "-f", tostring(i), "-l", tostring(i), "-r", tostring(dpi), "-png", "-singlefile", self.path, file },
  })
  if not ok then
    self.err = "pdftoppm isn't installed. Install poppler-utils (e.g. sudo apt install poppler-utils)."
    return
  end
  p.job, p.job_dpi, p.job_file = proc, dpi, file
  self.jobs = self.jobs + 1
end

-- Collect finished renders; swap in new images once they've loaded (no flash on zoom).
function View:poll()
  local busy = false
  for _, p in ipairs(self.pages) do
    if p.job and not p.job:running() then
      if p.job:exit_code() == 0 then
        p.next, p.next_dpi = zenne.load_image(p.job_file .. ".png"), p.job_dpi
      else
        p.failed = (p.job:read_err() or "")
      end
      p.job = nil
      self.jobs = self.jobs - 1
    end
    if p.next and (p.next:ready() or p.next:error()) then
      if p.next:ready() then p.img, p.dpi = p.next, p.next_dpi end
      p.next = nil
    end
    busy = busy or p.job ~= nil or p.next ~= nil
  end
  if busy then zenne.repaint(60) end
end

function View:toolbar(ui)
  ui:horizontal(function(ui)
    ui:label(string.format("Page %d of %d", self.current, #self.pages), { color = "muted", size = 12.5 })
    ui:right(function(ui)
      if ui:button("Open externally", { frame = false, color = "body", size = 12.5 }) then
        zenne.open_external(self.path)
      end
      ui:space(8)
      if ui:button("+", { tooltip = "Zoom in" }) then self.zoom = math.min(self.zoom * 1.2, 5) end
      ui:label(string.format("%d%%", math.floor(self.zoom * 100 + 0.5)), { color = "secondary", size = 12.5 })
      if ui:button("−", { tooltip = "Zoom out" }) then self.zoom = math.max(self.zoom / 1.2, 0.3) end
      if ui:button("Fit", { frame = false, color = "body", size = 12.5, tooltip = "Fit to width" }) then
        self.zoom = 1.0
      end
    end)
  end)
  ui:separator()
end

function View:draw(ui)
  if self.err then
    ui:space(60)
    ui:centered(function(ui)
      ui:label(self.title, { color = "bright", size = 16 })
      ui:space(6)
      ui:label(self.err, { color = "muted" })
    end)
    return
  end
  self:poll()
  self:toolbar(ui)
  local ppp = ui:pixels_per_point()
  ui:scroll(function(ui)
    local aw = ui:available()
    local base = math.min(aw - 40, 900) * self.zoom
    local first, last
    ui:centered(function(ui)
      ui:space(GAP)
      for i, p in ipairs(self.pages) do
        local w = base
        local h = w * p.h / p.w
        if ui:next_visible(h) then
          first = first or i
          last = i
          self:want(i, dpi_for(p, w, ppp))
          if p.img then
            ui:image(p.img, w, h, { border = true })
          elseif p.failed then
            ui:label("Couldn't render page " .. i .. ": " .. p.failed, { color = "red" })
            ui:space(h - 20)
          else
            local c = ui:canvas(w, h, { id = "page" .. i })
            c:rect(0, 0, w, h, "panel", 4)
            c:text(w / 2, h / 2, "Page " .. i, { color = "muted", align = "center" })
          end
        else
          ui:space(h)
        end
        ui:space(GAP)
      end
    end)
    self.current = first or self.current
    -- Free pages far from view; their renders stay cached on disk.
    if first then
      for i, p in ipairs(self.pages) do
        if (i < first - KEEP or i > last + KEEP) and p.img then
          p.img, p.dpi = nil, nil
        end
      end
    end
  end, { id = "pdf:" .. self.path, horizontal = self.zoom > 1.0 })
end

function View:close()
  for _, p in ipairs(self.pages or {}) do
    if p.job then p.job:kill() end
  end
  self.pages = nil
  collectgarbage()
end

zenne.opener { extensions = { "pdf" }, open = open }

zenne.command {
  id = "clear-cache",
  title = "Clear rendered pages",
  run = function()
    local dir = zenne.cache_dir()
    local n = 0
    for name in (zenne.exec("ls", { dir }) or ""):gmatch("[^\n]+") do
      if name:match("%.png$") and os.remove(dir .. "/" .. name) then n = n + 1 end
    end
    zenne.notify(string.format("Removed %d cached PDF pages", n))
  end,
}
