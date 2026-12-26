# Doppler

A native Mac app for live NEXRAD radar and National Weather Service warnings, built with
[Rune](https://github.com/anomalyco/rune).

## Run it

```sh
cargo run --release
```

Build `target/bundle/Doppler.app`:

```sh
tools/mac-app.sh
```

To release, set the version in `Cargo.toml`, push to `main`, then push a matching tag such as
`v0.1.0`. GitHub signs, notarizes and publishes the app.

## Use it

| Do this | To |
| --- | --- |
| Drag, or scroll with two fingers | Pan |
| Pinch, turn a mouse wheel, or hold ⌘ and scroll | Zoom |
| Click a dot, or press ⌘K | Change radar |
| Click a warning | Read it, see the storm's path, and when it comes near your places |
| 1, 2, 3, 4 | Reflectivity, velocity, storm-relative velocity, correlation coefficient |
| Space | Play or pause the past hour |
| ←, → | Step back or forward one scan |
| ↑, ↓ | Go to a higher or lower tilt |
| D | Dealias velocity, or show it as measured |
| L | Go to your location |
| P | Show your places: save one, rename it, or go to it |
| Click a pin | Go to that place |
| M | Measure: click two points, or drag from one to the other. Drag an end to move it, Esc to clear |
| R | Measure rotation: click where inbound meets outbound. Click elsewhere to move it, Esc to end |
| N, or zoom out | Show the whole country. Zoom in anywhere to return to live radar |
| S | Smooth, or show raw bins |
| W | Show the warnings list |
| T | Switch between dark and light |
| 0, +, − | Recentre, zoom in, zoom out |

## How it works

- `feed.rs` follows one site's Level II chunks in NOAA's public bucket. New radials land in the
  sweep a few seconds after the radar scans them. A second thread fetches the past hour at the tilt
  in view.
- `sweep.rs` assembles each pass at each tilt into one byte per gate.
- `dealias.rs` unfolds velocities that wrapped at the radar's limit.
- `gpu.rs` and `map.wgsl` upload that grid once. The shader finds each pixel's range and azimuth, so
  panning, zooming and smoothing never touch the data again.
- `rotation.rs` finds the strongest couplet near a point, and gives no number when the echoes are too
  few, too weak, too noisy or too close to the radar. Its limits were tuned on archived scans of
  tornadoes and of ordinary weather. Where velocities wrapped, a wrong unfolding can still pass for
  rotation, so the card says when a number rests on one.
- `mosaic.rs` fetches NOAA's national MRMS mosaic every two minutes while it's on show, and its past
  hour.
- `alerts.rs` polls `api.weather.gov` every 20 seconds for tornado, severe thunderstorm and flash
  flood warnings, and tornado and severe thunderstorm watches.
- `track.rs` projects a warned storm in a straight line from where the Weather Service last located
  it, until the warning ends. Arrival times are estimates: storms turn, speed up and slow down.
- `places.rs` keeps your saved places, and `ui/places.rs` draws their pins and panel.
- `zones.rs` looks up the county and forecast zone of each of your places, since watches name zones
  rather than draw a shape. This sends the place's coordinates to the Weather Service.
- `notify.rs` posts a notification when a warning or watch covers a saved place, and again only if it
  gets worse or reaches another one. Watches come without a sound.
- `panel.rs` decides what the warnings list and its button say.
- `recovery.rs` notices sleep, a lost network and a hidden window, and has the feeds catch up. After a
  gap the radar goes straight to the newest scan and refills the past hour. Radar downloads rest once
  the window has been out of sight for five minutes. Warnings never do.
- `location.rs` asks macOS where you are, only when you choose to go there.
- `ui.rs` lays out the controls and city names.
- `theme.rs` holds the dark and light colours of the controls and the map.

Storm-relative velocity takes off the motion given in the selected or nearest warning. Without one it
uses the wind the radar measures between 1 and 6 km up, and says so.

Finding your location needs the bundled app: macOS doesn't offer it to one run with `cargo run`.
Alerts for saved places also need the bundled app, with Doppler running and the Mac awake. Closing the
window leaves it running; quit it with ⌘Q.

`tools/build_basemap.py` rebuilds the map in `assets/` from US Census and Natural Earth data, both in
the public domain.

## Website

`web/` is the landing page, built with Nuxt.

```sh
cd web
pnpm install
pnpm dev
```

`pnpm generate` writes a static site to `web/.output/public`.

Do not rely on Doppler as your only source of warnings.
