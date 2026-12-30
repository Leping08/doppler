# Doppler

A native app for live NEXRAD radar and National Weather Service warnings, on a Mac, on 64-bit Windows 10 and 11, and on
Android phones, built with [Rune](https://github.com/anomalyco/rune).

## Run it

```sh
cargo run --release
```

Build `target/bundle/Doppler.app`:

```sh
tools/mac-app.sh
```

Build `target/windows/Doppler-windows-x64.zip`, on a Mac:

```sh
brew install mingw-w64
rustup target add x86_64-pc-windows-gnu
tools/windows-zip.sh
```

That holds a folder to unzip anywhere, with `Doppler.exe` to double-click. It isn't signed, so Windows warns the first
time: *More info*, then *Run anyway*.

The map's shaders go in it already compiled, since Windows takes many seconds over them. After changing a shader, what a pipeline
is given or Rune's version, make them again. The first of these works anywhere, and the second only on Windows, with Python:

```sh
cargo run -p doppler-shaders
python tools/shaders/compile.py
```

The first writes the shaders in Direct3D's language to `assets/windows/shaders/`, and the second compiles them there with Windows' own
compiler. Until both are done the tests fail and the zip won't build. An app built without them still works, and its log says which
shaders Windows had to compile.

Build `target/android/doppler.apk` for Android 11 and newer, on a Mac:

```sh
rustup target add aarch64-linux-android
tools/android-app.sh
```

It needs Google's Android tools, Java and Kotlin in `~/Library/Android`, and the script says which. It signs the app with the key
in `~/Library/Application Support/doppler-signing`. Android takes an update only if it's signed with that same key, so keep a copy of
that folder somewhere safe, and never in this project. Open the file on a phone to install it. Android first asks whether to allow
apps from wherever it came from. `tools/android-app.sh check` builds `target/android/map-check.apk`, which only tries out a phone's
graphics chip.

To release, set the version in `Cargo.toml`, push to `main`, then push a matching tag such as
`v0.1.0`. GitHub signs, notarizes and publishes the app.

## Use it

Everything can be done with the mouse:

- *Radar*, *Satellite*, *Rainfall* and *Forecast* at the top left change what the map shows. The radar's name beside them finds another one.
- *7 days*, *Layers*, *Go to* and *More* at the right each open a panel beside them, one at a time. Its X, the same button again or
  Esc puts it away, and so does a click on the map, except for *7 days* and your places, which stay while you use the map.
- *Layers* turns on what's drawn over the map, and the number on its button is how many are on. A line names those that don't go with the
  view you're in. *Go to* has your location, the whole country, your places and other radars. *More* has the tools that measure, two maps
  side by side, the three maps, alerts and units.
- The bar at the bottom goes with what the map shows. Beside play is the time, and how old it is. Click it for the speed and
  what happens at the end. While you look at the past, *Now* beside it goes back.
- The button at the bar's lower left says what's on show, such as *Reflectivity*. Click it for the others, each with a line on what it's
  for. The radar's tilt, dealiasing and smoothing are in the same card, and while one isn't as usual the button says so, as in *1.8° tilt*. Rainfall has its three periods and smoothing in the bar itself.
- *Satellite* shows clouds by themselves, with no radar, and the bar plays their past hour. *Satellite clouds* in *Layers* is another
  thing: it puts clouds under the radar, and stays as you left it there.
- To see the streets through the clouds, drag the slider from *Solid* towards *Clear*. It's with the kinds of picture, in the card of the satellite's
  view and in *Layers*. It's one setting, for every kind of cloud in both places, and *Clear* still leaves some cloud.
- *7 days* is the ordinary weather forecast for one place, from the National Weather Service: each day's high and low, its weather and
  the chance of rain or snow. Click a day for its hours, the day and the night in words, and the wind. It opens on where you are, and
  the buttons above the days have your places and *Pick on the map*. The times are the place's own. It covers the United States and its
  territories, and isn't the *Forecast* view, which draws weather models on the map.
- The button at the top right counts the warnings and opens their list. Tornado, severe thunderstorm and flash flood warnings and
  the two kinds of watch each have a colour of their own there, and the grey dot counts all the others. In the list your places come first, then
  the urgent ones, then the others on land and at sea. Where there are more than three of a kind, click the line that counts them to see them.
- Over a forecast, the button at the bar's upper left names the model and its run. Click it to choose another model, or to change the run:
  click the run's name for a list of those before it, or the arrows beside it to
  step to the run before or after. The time on show stays put. *Play the runs* goes through them from the oldest to the newest, to
  show how the forecast for that time changed. While an older one is on show the bar and the map say *Older run*, the timeline has
  only that run's hours, and *Back to newest* in the bar ends it. Older runs are for a single map, not two side by side.

On an Android phone everything is a tap:

- *Radar*, *Satellite*, *Rainfall* and *Forecast* are along the bottom, with play and the times above them. The button beside the
  colours chooses what to show. Held sideways, the four are down the left side.
- *7 days*, *Layers*, *Go to* and *More* are at the right. They have what they have on a
  computer. Tap a day of the *7 days* to open it. What they open slides up from the
  bottom, and its X, a tap on the map or Android's Back puts it away, one thing at a time.
- *Clouds*, from *Clear* to *Solid*, sets how much of the map the clouds hide. It's above the kinds of picture in *Satellite*, and under
  *Satellite clouds* in *Layers*. While your finger is on it, the rest of the sheet steps aside so the map shows.
- Drag to move, pinch to zoom, and hold a finger on the map to read the value there. The radar's name at the top left finds another one.
- A tornado, severe thunderstorm or flash flood warning at one of your places, or within 50 miles of one, is across the top in its own
  colour, with how far away it is. The button at the top right counts the rest, and says *elsewhere* when none of them is at your places.
  Tap either for more. In the list your places come first, then what's near them. Your location counts as a place once you've gone to
  it or opened its week. With no place to go by, Doppler can't tell what's near you, and only the button counts the warnings.
- On mobile data, clouds show only their newest picture until you press play, and Doppler first says about how much the past hour takes.
- Alerts come only while Doppler is on your screen: off it, Doppler rests and Android may stop it. Don't count on it to wake you.

It has four widgets for the phone's home screen, each for one of your saved places:

- *Today* has the day's high and low and the chance of rain or snow. *Next days* has the same for as many days as there's room for.
- *Rain and temperature chart* has a line for each over the next 24 hours, one above the other.
- *Radar picture* has the radar about 40 miles around the place.
- To add one, hold a finger on an empty part of the home screen, tap *Widgets*, then *Doppler*, and drag one out. It asks which place, or takes
  the only one you have. Hold a finger on it to make it larger or smaller, or to pick another place: Android 11 has no button for that, so there you take
  it off and add it again.
- Tap one to open Doppler at that place.
- A widget is never live, and says when what it shows is from. Android decides when it may update: about every hour for a forecast, and
  every 15 minutes for the radar, or later while the phone lies still. A forecast that hasn't updated for 3 hours fades and says so, and after a day
  it's gone. A radar picture is usually 5 to 20 minutes old, and after about half an hour it's gone.
- No widget says anything about warnings, so a quiet one doesn't mean that there are none.
- Each radar picture takes 50 to 400 KB, the most when it rains all around. In a day of rain that's up to 40 MB, on mobile data too. The forecasts take
  very little.

On a computer keys do the same things, and on a Mac the menu bar lists them. On Windows, hold Ctrl where this says ⌘:

| Do this | To |
| --- | --- |
| Drag, or scroll with two fingers | Pan |
| Pinch, turn a mouse wheel, or hold ⌘ and scroll | Zoom, down to single streets and buildings |
| G | Next map: dark, white, or satellite photos with roads and names on them |
| Click a dot or the radar's name, or press ⌘K | Change radar |
| Click a warning | Read it, see the storm's path, and when it comes near your places. Click again to close it |
| Choose *Winter, wind and other warnings* in *Layers* | Take every warning but the tornado, severe thunderstorm and flash flood ones off the map, or put them back. Off, they also leave the count at the top right and the list, except at your places, and those there still notify you |
| Click *Satellite* | See clouds without the radar. Warnings still show and notify you. Choosing a radar, a product, rotation, a cross-section or side by side goes to the radar's view, and so does clicking a notification. Storm cells need the radar, and measuring gives no beam height here |
| 1 to 6 | Reflectivity, velocity, storm-relative velocity, correlation coefficient, spectrum width, differential reflectivity |
| 7, 8, 9 | Total rainfall over the past 24, 48 or 72 hours. Point at the map for an amount. Same key or Esc for the radar or the satellite, whichever you came from |
| F | Forecasts ahead of now, from weather models. Violet words and a violet dot in the bar mean it's a forecast, not radar. Same key or Esc for the radar or the satellite, whichever you came from |
| K, Q | Next model, next field: simulated radar 1 km up or rain and snow, totals, temperature, dew point, wind, gusts, pressure, storm energy, storm rotation, and wildfire smoke near the ground or overhead. Under *Upper air*, the jet stream, spin, temperature and moisture higher up |
| Click the model's name in the bar, then GEFS, Euro ensemble or REFS | See many forecasts together: their average, how far they disagree, or the chance of something like an inch of rain. Three buttons over the fields choose which |
| Z | Write a forecast's values across the map. Off until you ask for it |
| V | See two products side by side, or over a forecast, two models. Click a half to choose which one the bar and keys change |
| Press play under the map, or Space | Play or pause the past hour, or a forecast |
| Click the time in the bar | Choose how fast that plays, from half speed to four times, and what happens at the end: stop, start over, or rock back and forth. *Now*, beside it while you look at the past, goes back |
| Press the arrows beside play, or ←, → | Pause, and step back or forward one scan, or a forecast's next step: 15 minutes, an hour or more |
| ↑, ↓ | Go to a higher or lower tilt |
| D | Dealias velocity, or show it as measured |
| B, ⇧B | See the same spot from the next or previous radar that reaches it |
| L | Go to your location |
| P | Show your places: save one, rename it, or go to it |
| Click a pin | Go to that place |
| M | Measure: click two points, or drag from one to the other. Drag an end to move it, Esc to clear |
| R | Measure rotation: click where inbound meets outbound. Click elsewhere to move it, Esc to end |
| X | Cross-section: click two points to see a slice through the storm between them, by height. Striped areas weren't scanned |
| Choose *Sounding* in *More* | See the air above a spot, from the ground up: click the map, and a panel draws its temperature, moisture and winds by height, and says what they mean for freezing and storms. Click elsewhere to move it, point at the diagram for values, and press its X to close it |
| C | Storm cells: the radar's own tracking, with recent paths and forecasts, and rings where its algorithms flag rotation, joined to their cell. Click one for more |
| I | Satellite clouds under the radar: infrared, water vapor, storm tops, true color or visible |
| E | Next kind of cloud picture, under the radar or by itself. With the clouds off, it brings back the last one |
| O | Weather stations: temperature, dew point and wind. Hover over one for more |
| A | Wildfires burning now in the US, and the ground they've burned. Click one for its size, containment and latest report. Smaller ones appear as you zoom in |
| J | Hurricane tracks: the National Hurricane Center's forecast for each tropical storm, with where it has been, how strong it may be, the cone its centre may stay in, and coasts under a watch or warning. Click one for more, or choose it in the list to go there |
| U | Sunrise and sunset: day, twilight and night on the map, and the line where the sun is rising or setting. *Layers* can then add a card with the sun's direction, height and times at a place, and a ring that shows the directions on the map |
| H | Road and county names, which appear as you zoom in |
| Y | Open *Layers* |
| N, or zoom out | Show the whole country. Zoom in anywhere to return to live radar |
| S | Smooth, or show raw bins |
| W | Show the warnings list |
| T | Switch between the white and dark maps |
| 0, +, − | Recentre, zoom in, zoom out |
| ⌘, | Open *More*, which has the settings: the map, which can also follow the system between dark and white, and the units for distance, rainfall, height, wind and temperature |

The smaller dots are 45 airports' Terminal Doppler radars, which you'll see once you zoom in from the whole
country. They show finer detail within 89 km, and the lowest tilt's reflectivity on to 417 km. They measure
only reflectivity and velocity, so the other products are dimmed, and come back with a radar that has them.
Doppler goes to one only when you choose it.

On a Mac every command is in the menu bar too. Windows has none, so there *More* also has the links and *Quit Doppler*.

Doppler reopens with the radar, product, tilt, layers and part of
the map you left, showing the radar or the satellite, whichever was on last.

## How it works

- `feed.rs` follows one site's Level II chunks in NOAA's public bucket. New radials land in the
  sweep a few seconds after the radar scans them. A second thread fetches the past hour at the tilt
  in view.
- `feed/bucket.rs` finds a radar's newest volumes in that bucket, and fetches their chunks.
- `feed/airport.rs` does the same for an airport's radar, from NOAA's Level III files. A scan of each tilt
  comes about every six minutes, and the lowest about every minute with storms near the airport. Not every
  airport's radar is always on the air.
- `feed/history.rs` fetches the past hour at one tilt, newest first, for both kinds of radar.
- `level3.rs` lists, names and opens an airport's files, and the storm cells'.
- `forecast.rs` says what every weather model has to provide, with a guide to adding one at the top.
  `forecast/field.rs` holds what they can show, in units they share, and `forecast/field/colors.rs` their colours. `forecast/grib.rs` reads
  their GRIB2 files, `forecast/grid.rs` places their cells on the map, and `forecast/picture.rs` puts a field's
  parts together. `forecast/picture/rate.rs` works out how fast rain and snow fall, and `forecast/picture/example.rs` makes up a
  storm for snapshots.
- `forecast/feed.rs` finds which runs are out and fetches only the field and times on show, and a few ahead.
  `forecast/downloads.rs` gets a field's pieces out of a model's files, and adds up totals that come in parts.
  `forecast/view.rs` is the forecast on show: `forecast/view/pictures.rs` chooses what to fetch and keep, and
  `forecast/view/playing.rs` moves through its time. `forecast/view/timeline.rs` is the timeline: each hour comes from the newest run that has it, and says which. A run's hours
  come out one by one, so later ones may be from the run before. Where a model has every 15 minutes, those have shorter
  marks, and playing goes through time at one speed as steps change from 15 minutes to an hour.
- `forecast/runs.rs` puts an older run on show, steps from run to run and plays them, up to ten that reach the time on show. They're
  looked for only once someone asks, one at a time. A run that has nothing for the time is passed over and says why. Totals of
  every run begin when the newest one did, so a longer run doesn't look wetter: what fell before is taken away, and a run
  without that hour says it can't be compared. `ui/forecast/runs.rs` has the controls, and what says that it's an older run.
- Two models side by side always show the same field at the same time, and each half names its model, run and cell size.
  The timeline has only the times both have, until one of them ends. Rain and snow add up from the start of a run, so
  those come from the newest runs that started together. Two models that agree can still both be wrong.
- Simulated radar is what a radar would see 1 km above the ground, in every model that has it: HRRR, RRFS and GFS. The strongest
  echo at any height would show more, but it smears storms with rain and ice that are far overhead. It's in steps of 5 dBZ with
  crisp edges, in the live radar's colours, from 10 dBZ up, and rain and snow rates are in steps too. Smooth rounds the outlines
  and leaves the edges crisp, and each cell's centre keeps its own colour. Without it you see the model's square cells. From far
  out a pixel blends the colours of all the cells under it, so that small showers neither vanish nor flicker.
- `gpu/forecast.rs` and `gpu/forecast.wgsl` draw a forecast in its model's own cells, with arrows for wind, a thin
  line at freezing and lines of equal pressure: every 4 millibars, then 2, then 1 as you zoom in. Over spin, lines of equal
  height do the same at 6, 3 and 1 decametres. Smoothing rounds off the cells and never goes past the values around it.
  Stripes mean the model has nothing there. `ui/forecast.rs` is its bar, and `ui/forecast/` has the bar's parts: the timeline, the
  legend, the readout and the small print in `notes.rs`. `ui/menus.rs` has the cards that choose the field, the model and the run.
  `ui/forecast/over_map.rs` is what's over the map. Over it, warnings are outlines of those in effect now: no forecast says where there will be warnings.
- Higher up there are four fields. The jet stream is the wind at 250 mb, about 6 miles up. Spin aloft shades relative
  vorticity at 500 mb, about 18,000 feet up, with lines of how high that level is: they dip south in a trough and bulge north in
  a ridge. Yellow to purple turns counterclockwise, and storms get their push just ahead of it. Blue turns the other way.
  Temperature aloft is at 850 mb, about a mile up, with the wind there. Where the ground is higher than that, as in the Rockies,
  it's striped and not made up. Moisture overhead is precipitable water: how deep all the vapor above you would lie as rain.
- `forecast/spin.rs` works spin out from the wind on a model's own grid, for models that don't give it, and takes the Earth's own
  turning away from those that count it in. Cells of 3 km show every thunderstorm, so there it's averaged over 27 km.
- `forecast/isobars.rs` finds where to write the lines' values, once for each picture, and `forecast/isobars/extremes.rs` the
  highs and lows. They work from a smoothed copy, which `forecast/isobars/smoothing.rs` makes, since sea-level pressure over mountains is a guess full of specks. The colours, the value under the
  pointer and the number at a high or low are the model's own. `ui/forecast/marks.rs` writes them on the map.
- `aside.rs` keeps the loop and tools you left on the radar while rainfall or a forecast is in its place, and goes
  between the radar and the satellite. The radar's feeds rest while the satellite is on show, but the scans it had stay in memory,
  so it's back at once.
- `forecast/hrrr.rs` is NOAA's HRRR: the lower 48 states in 3 km cells, out to 18 hours every hour and to 48 hours
  four times a day. The first 18 hours come every 15 minutes, except snowfall, pressure, storm energy, rotation,
  smoke and everything higher up, which the bar marks "Hourly only". `forecast/noaa.rs` reads the lists of contents NOAA
  puts beside each file.
- `forecast/rrfs.rs` is NOAA's RRFS, which took over from NAM in November 2026: the lower 48 states in 3 km cells, out to
  18 hours every three hours and to 84 hours four times a day. The first 18 hours come every 15 minutes, except storm
  energy, rotation, smoke and everything higher up. What's on levels above the ground is in larger files of its own.
- Smoke comes from the HRRR and RRFS, which start it from the fires satellites see and carry it on the wind. Near the ground
  it's fine particles in micrograms per cubic metre, 8 m up. The marks on its colours are where EPA's air quality steps
  begin, but those are for a 24-hour average of every kind of fine particle, and this is smoke alone at one moment, so the
  bar never calls it an air quality reading. Smoke overhead is all of it up to the top of the sky, which dims the sun even
  where the air below is clear.
- `forecast/nbm.rs` is the National Blend of Models, which weighs many models by how well they've done lately: the lower 48
  states in 2.5 km cells, out to 11 days four times a day. It has no simulated radar, and of what's higher up only the moisture.
  Its rain and snow totals come every six hours.
- `forecast/gfs.rs` is NOAA's GFS: the whole world, out to 16 days four times a day. Temperature, dew point, wind and the
  first two days' rain are in the model's own 13 km cells, and the rest in 25 km ones. The bar says which. It gives no
  snowfall, so that's worked out from its rain and snow, at ten inches from each inch of water.
- `forecast/ecmwf.rs` is ECMWF's two models, over the whole world. The Euro (IFS) goes 15 days out twice a day and 6 days
  out twice more, in cells of about 10 km. Those files come about two hours after its 25 km ones, which a new run shows
  until then. Euro AI (AIFS) goes 15 days out four times a day, only in 25 km cells. Neither has simulated radar, so they
  show how fast rain and snow fall, averaged since the step before. Euro AI has no moisture
  overhead, as its figure counts the water in clouds too. `forecast/aec.rs` unpacks their fields.
- Three models run many forecasts from slightly different starts. `forecast/ensemble.rs` has the ways to look at them, with their
  colours and limits. An average smooths out the worst weather and is no forecast of its own, so the bar, the value at the
  pointer and each half's header always say it's one, and of how many. A file that doesn't say the same of itself is refused. How
  far they disagree is the standard deviation: usually about two in three are within that much of the average. `ui/forecast/together.rs` has the words.
- `forecast/gefs.rs` is NOAA's GEFS: 30 forecasts of the whole world in 25 km cells, out to 10 days four times a day. NOAA leaves
  out the one that starts from its best guess, and works out no chances. The wind is that of the average, so
  winds from opposite directions cancel out.
- `forecast/euro_ensemble.rs` is ECMWF's: 51 forecasts of the whole world in 25 km cells, out to 15 days twice a day. What it works
  out from them is pressure, the jet stream, temperature aloft, and chances of rain and gusts over 24 hours.
- `forecast/refs.rs` is NOAA's REFS: up to 14 forecasts by RRFS and HRRR over the lower 48 states in 3 km cells, out to 60 hours four
  times a day. Fewer of them go past 42 hours, and the count on show follows. Its chances of rain and snow are averaged over 6 to 60 miles
  around, wider where the forecasts agree less, since storms are often a little off their place. Freezing is for the very spot.
- A sounding over any of these is from one forecast, the GFS, and says so.
- `sweep.rs` assembles each pass at each tilt into one byte per gate, and a second for the moments a radar sends in
  two. No value is rounded.
- `dealias.rs` unfolds velocities that wrapped at the radar's limit.
- `gpu.rs` and `map.wgsl` upload that grid once. The shader finds each pixel's range and azimuth, so
  panning, zooming and smoothing never touch the data again. `gpu/views.rs` tells each drawing where the camera is and what
  to use, in small buffers that the weakest phones can read too. `gpu/shaders.rs` lists the shaders and what each pipeline is given.
  `gpu/uploads.rs` keeps what's on the graphics card, `gpu/pen.rs` draws lines, dots and fills, `gpu/warnings.rs` the warnings that
  stand out and the selected storm's path, and `gpu/measures.rs` the ruler and the two sides of a rotation.
- `basemap.rs` reads the map that comes with the app, for the shader and for the widgets.
- `tiles.rs` works out which map tiles the view needs and what stands in until they come. `tiles/fetch.rs`
  fetches them on threads of their own, `tiles/cache.rs` keeps up to 300 MB of them in
  `~/Library/Caches/doppler`, and `tiles/mvt.rs` reads the streets. `gpu/ground.rs` and `ground.wgsl` draw
  them, and `ui/streets.rs` writes the names and credits. Without them the embedded map still works.
- `radar.rs` holds what has come from the radar on show, and changes to another one or another tilt.
- `sounding.rs` is the air above one spot in a forecast. It follows the timeline and the run once those rest, never fetches while they
  play, and keeps the last few files in memory. `sounding/source.rs` starts from the run on the map and chooses the model: the GFS for itself, the RAP
  under the HRRR and RRFS, which are read at only a few heights, and the GFS wherever neither will do. The panel says which, and why.
  NOAA's [NOMADS](https://nomads.ncep.noaa.gov) cuts out the piece of the file, two degrees across, so it's never told the
  exact spot. `sounding/feed.rs` asks for one at a time, ten seconds apart as NOAA wishes, and waits longer if it's turned
  away. `sounding/block.rs` finds the cell nearest the spot in a file and drops the levels below its ground.
- `sounding/profile.rs` does the sums on one cell's air: the freezing level, the energy of rising air and what holds it
  back, the change of wind with height, and the moisture. `sounding/skewt.rs` places it all on a skew-T diagram,
  `ui/sounding.rs` draws the panel, and `sounding/example.rs` makes up profiles for pictures and tests.
- `measuring.rs` measures between two points, and draws the line that `section.rs` slices along.
- `motion.rs` works out how storms here are moving, which storm-relative velocity takes off.
- `picker.rs` searches for a radar by name or code.
- `polling.rs` asks a service the same thing every so often while its layer is on show. The stations, wildfires and hurricanes
  each say what to ask and how often.
- `threads.rs` starts the threads that work beside the window.
- `playback.rs` plays, pauses and steps through the past hour. It goes by the clock: a frame stays for as long
  as the real gap to the next has earned, though a long gap holds it only so long, and the hour takes about as
  long as ever. It also holds the speed and what happens at the end, which a forecast shares. A forecast never
  skips a step: at a high speed it waits for the next picture. It loads ahead the way it's going, and keeps what
  it will need soonest. A long one doesn't fit in memory, so one left looping pauses after ten times through.
  `ui/playing.rs` draws the buttons.
- `rotation.rs` finds the strongest couplet near a point, and gives no number when the echoes are too
  few, too weak, too noisy or too close to the radar. Its limits were tuned on archived scans of
  tornadoes and of ordinary weather. Where velocities wrapped, a wrong unfolding can still pass for
  rotation, so the card says when a number rests on one.
- `section.rs` slices the newest scan at each tilt along a line, at each beam's true height. It fills only
  small gaps between beams, and leaves out scans too old to go with the rest.
- `compare.rs` splits the map in two halves that share the camera, radar, tilt and time. A forecast's halves share the
  camera too.
- `nearby.rs` finds the radars that reach the middle of the view, nearest first.
- `mosaic.rs` fetches NOAA's national MRMS mosaic every two minutes while it's on show, and its past
  hour, all at full detail. It keeps only the tiles of a picture that have something in them.
- `national.rs` moves between one radar and the whole country.
- `rainfall.rs` fetches MRMS rainfall totals, which come hourly and run to the time shown rather than to
  now. The one made with the most rain gauges arrives about an hour late. If it's missing, the bar says
  what stands in for it. They are estimates, and snow counts as the water in it.
- `cells.rs` reads the radar's own storm tracking and circulation products. They are estimates too: they
  miss storms and flag false ones.
- `satellite.rs` keeps the clouds that go with the radar scan on show, and says how old they are. They come from
  the GOES-East and GOES-West satellites, about 3 minutes after a scan of the lower 48 states begins, every 5
  minutes. Each satellite also scans two boxes about 600 miles across every minute, where forecasters point
  them, and a view inside one uses it. Alaska, and views that reach well past the states, use scans of the whole
  disk, every 10 minutes. The satellite is too low in the sky over Alaska's far northern tip, so that stays
  empty. While the past hour plays, the clouds glide from picture to picture, so they're where they'd be at each
  scan's time. Those are estimates and the label says so. Paused, they come to rest on the nearest real picture,
  and they're never carried past the newest. In the satellite's own view, `satellite/alone.rs` gives the clouds
  an hour of their own to play, so they never wait for a radar. It's fetched once you play it or step back.
  `satellite/picture.rs` is what a picture is made of, `satellite/plan.rs` what to fetch for a view, `satellite/shown.rs` the
  clouds on show and on their way between two pictures, `satellite/status.rs` what's said of them, and `satellite/example.rs`
  made-up ones for scenes.
- `satellite/drift.rs` works out how the clouds moved between two pictures, once for each two, on the feed's
  thread. It matches patches of cloud, from the whole view down to about 8 pixels apart. Halfway between two
  pictures ten minutes apart, infrared and water vapor come out about half as far off the real picture from then
  as a plain fade would be. Nothing goes faster than a jet stream. Where a movement doesn't make the two agree
  any better, as with new cloud, it stays put and one picture fades into the other, and where one of them has
  nothing to show the other shows alone.
- `satellite/kind.rs` holds the five kinds of picture and their colours. Infrared (channel 13) shows cold
  cloud tops day and night, so low cloud and fog may not show, and very cold ground can look like thin cloud.
  Water vapor (channel 9) shows moist and dry air a few miles up, not at the ground. The other three need the
  sun. Visible (channel 2) shows sunlit cloud, and snow looks much the same. Storm tops is visible with the
  colours of infrared on its cold cloud. True color mixes channels 1, 2 and 3. There's no green among them, so
  that's worked out, and the colours are held back so that none passes for radar. Where the sun is too low,
  storm tops and true color turn to infrared and say so, and visible is striped.
- `satellite/feed.rs` decides which pictures a view still needs, fetches them, and lets old ones go.
- `satellite/goes.rs` finds the satellites' files in NOAA's public buckets and fetches only the squares in view,
  with pixels as fine as the screen can show. Under the satellite they're 2 km across, or for sunlight 1 km or
  0.5 km as you zoom in. `satellite/goes/paint.rs` turns their numbers into coldness, sunlight and colour. Over the northern states they're up to twice as tall. Red light has no 1 km pixels of
  its own, so those take their detail from channel 3. A picture takes from 0.1 MB around one radar to 20 MB over
  the whole country, and one of the whole disk up to 40 MB in one channel and 120 MB in true color. An hour
  takes about 150 MB at most, or just under 200 for one of the whole disk in one channel: 30 to 45 MB around a
  radar in sunlight, and 65 to 140 MB over the whole country, which is at 2 km then, with a picture every 10 or
  15 minutes of the kinds that need more files. From farther off, their hour covers only the states and the
  ocean to Hawaii. `satellite/hdf5.rs` reads those files, and `satellite/sunlight.rs` evens out the sun's light
  from morning to evening and takes the air's haze off true color.
- `satellite/nowcoast.rs` fetches coarser pictures from NOAA nowCOAST when the files can't be had. The clouds'
  label says so. Its water vapor is from higher up, channel 8, its infrared is channel 14, and it has no
  color.
- `gpu/clouds.rs` and `gpu/clouds.wgsl` draw the clouds. The shader places each pixel on the curved Earth as
  the satellite saw it, so they line up with the map at ground level. Between two pictures it carries both along with the clouds'
  movement, and fades one into the other. How solid they are is one number for the shader, so changing it fetches and
  prepares nothing. High cloud leans away from the satellite, though: the top of a tall storm can show 10 miles or more beyond its rain.
- `stations.rs` reads the Aviation Weather Center's file of airport reports, most of them hourly.
- `fires.rs` reads the National Interagency Fire Center's public list of wildfires every 15 minutes, and their burned
  areas every hour or when there's a new fire. A fire counts as burning if it was found or reported on in the past two
  weeks, isn't fully contained, and is at least a tenth of an acre. Planned burns are left out. Not every fire has a burned
  area, and one can be weeks older than the fire's latest report, so the card dates both. If the list can't be had, the
  map says so rather than showing no fires. `gpu/fires.rs` draws the burned ground under the radar and smoke, with a thin
  outline and a flame over them, and `ui/fires.rs` has the names and the card. Fires are of now, even over a forecast.
- `hurricanes.rs` follows the National Hurricane Center's list of the storms active in the Atlantic and the eastern and
  central Pacific. It asks every ten minutes while the layer is on, and fetches a storm's files only when they change.
  Advisories come every six hours, or every three with a coast under a watch or warning, and the card says when one is
  overdue. `hurricanes/advisory.rs` reads them, and `hurricanes/shapefile.rs` opens the files they come in.
- The cone is where a storm's centre may go, not how big the storm is, and the centre stays inside about two times in
  three. A number on the track is the hurricane's category, S is a tropical storm, D is a depression, and a hollow mark is a
  storm that's no longer tropical. The times are on your own clock. Over a forecast these are still the Hurricane Center's, and
  the model may have the storm somewhere else. A track goes on past 180 degrees, but the map has
  no land there.
- `gpu/hurricanes.rs` draws the cones, tracks and coasts, with the cone's tint under the radar so that no echo changes
  colour. `ui/hurricanes.rs` writes the marks, the list and the card.
- `sun.rs` works out where the sun is on your computer, with NOAA's solar equations. Rising and setting times are for
  a flat, clear horizon at sea level, as almanacs give them, so hills and unusual air can shift the real thing by
  minutes. Dawn and dusk are the start and end of civil twilight. The card is about whichever of your places in view
  is nearest the middle, or else the middle of the view. On the ring around it the rim is the horizon and the middle
  is straight up. Both are off until you turn them on in *Layers*. While a past scan is on show, the sun is
  where it was then. `ui/sun.rs` draws the card and the ring.
- `alerts.rs` is what a warning is, and the list of those in force. `alerts/feed.rs` polls `api.weather.gov` every 20 seconds for tornado, severe thunderstorm and flash
  flood warnings, and tornado and severe thunderstorm watches. A second request, each minute, gets every other
  warning the Weather Service has, on land and at sea, which can be hundreds. The first never waits for it, and if either
  fails the app says what's missing rather than that there are no warnings. Other watches, advisories and statements aren't shown.
  `alerts/read.rs` reads the answers and joins the parts of a warning.
- `kinds.rs` lists the kinds of warning, how pressing each is, and which share a colour. A few times a day `alerts/feed.rs` checks them
  against the Weather Service's own list, and asks for any warning that has been added since.
- `areas.rs` holds the outlines of the Weather Service's counties, forecast zones and fire weather zones, since most of these
  warnings name zones rather than draw a shape. It joins the zones of a warning so that no border shows inside it. A zone
  redrawn since the file was made is still listed and matched to your places, and the list says the map can't show it.
- `gpu/others.rs` draws those warnings as thin outlines, with a faint tint under the radar where one is in force now. One
  that's still to start has only a fainter outline. Tropical warnings are left to the hurricane tracks while those mark the coast.
- `track.rs` projects a warned storm in a straight line from where the Weather Service last located
  it, until the warning ends. Arrival times are estimates: storms turn, speed up and slow down.
- `places.rs` keeps your saved places, and `ui/places.rs` draws their pins and panel.
- `zones.rs` looks up the county, forecast zone and fire weather zone of each of your places, since most warnings name one of
  those rather than draw a shape, and looks again each day in case they're redrawn. Until it has all three, the
  place says it can't be checked. This sends the place's coordinates to the Weather Service. While the sun's
  card or ring is on, it looks up time zones too: for the place shown, or for the middle of the view to about a kilometre.
- `notify.rs` posts a notification when a warning or watch covers a saved place, and again only if it
  gets worse or reaches another one. Those that need acting on within minutes or threaten lives make a sound. Watches, and slow
  warnings such as winter storms, floods and gales, don't, and several slow ones at once come as a single notification. What it has told
  you is kept in `told.json`, so a warning that lasts for days isn't told again each time you open Doppler.
- `panel.rs` decides what the warnings list and its button say.
- `platform.rs` picks the file for the system Doppler runs on, and each of those has everything that differs there:
  `platform/mac.rs`, `platform/windows.rs`, `platform/android.rs`, and `platform/other.rs` for the rest, which a new system starts from.
  `platform/windows/trouble.rs` keeps the log and says on screen what went wrong, and `platform/windows/report.rs` writes its words.
  `platform/windows/compiled.rs` picks the compiled shaders that fit, and `tools/shaders/` translates and compiles them.
  `build.rs` puts those, the icon and the version from `assets/windows/` in the exe. `android/` has what an Android app needs besides Rust:
  `DopplerActivity.kt` is its screen, `Where.kt` finds the phone, and the icons are drawn after `assets/icon.svg`. `Widgets.kt` puts the widgets on
  the home screen and says when they're renewed, `Picture.kt` paints what Rust drew, and `PickPlace.kt` asks which place one is for.
  `platform/android/widgets.rs` takes their questions.
- `widgets.rs` decides what the phone's widgets show, fetches their forecasts and keeps them in the app's cache. `widgets/today.rs`, `widgets/days.rs`,
  `widgets/chart.rs` and `widgets/radar.rs` draw one each, as a list of shapes and words that `widgets/picture.rs` hands to Android.
  `widgets/layout.rs` fits them to the widget's size and to large words. The radar picture is from NOAA's one file of the lowest tilt, which stays in
  memory: only its time is saved. `widgets/example.rs` has some to look at on a computer, which `ui/widgets.rs` draws:
  `--scene widgets --window widgets`, or `widgets-large`, `widgets-old` and `widgets-sizes`.
- `limits.rs` says how much Doppler keeps in memory, stores and fetches, on a computer and on a phone, all in one place.
- `recovery.rs` notices sleep, a lost network and a hidden window, and has the feeds catch up. After a
  gap the radar goes straight to the newest scan and refills the past hour. Radar downloads rest once
  the window has been out of sight for five minutes. Warnings never do.
- `moving.rs` pans, zooms and flies the map, and drifts it on after a throw.
- `location.rs` asks the system where you are, only when you choose to go there or to see its next seven days. The *7 days* button by
  itself never brings up the system's question: until you've allowed it, the panel offers *Use my location*.
- `week.rs` is the next seven days at one place, and which place that is. `week/feed.rs` asks the Weather Service for it, only while it's
  open, and keeps the answer for as long as the service says. This sends the spot's coordinates to the service. `week/read.rs` makes days of the
  service's half days and hours. Once a day is over only its night is left, so the row says *Tonight* and has no high. A forecast that
  can't be updated, or is a day old, says so above the days. `week/example.rs` is a real one, for pictures and tests.
- `ui/week.rs` draws the list of days, `ui/week/hours.rs` a day's temperatures and chances of rain by the hour, `ui/week/pictures.rs` the
  small pictures of the weather, and `ui/week/scenes.rs` has its states for pictures. Wind is in miles an hour there, or kilometres an hour with
  Celsius, since few people outside of flying and sailing think in knots. Choosing any unit but knots in the settings changes it there too.
- `command.rs` lists everything you can do, with its name and key, and `menu.rs` builds the menu bar from
  it.
- `memory.rs` hands large blocks of memory back to macOS as soon as they're done with, which macOS doesn't do itself.
- `prefs.rs` keeps your settings and where you left off, and `units.rs` writes every measurement. `files.rs` saves
  both your settings and your places without losing a file it couldn't read.
- `names.rs` holds county names and interstate shields.
- `menus.rs` keeps track of which menu, card or panel is open: one at a time, and a click on the map closes most of them.
- `ui.rs` puts the window together. `ui/` has the parts: `ui/ground.rs` for the map, its cards and what covers it, `ui/labels.rs`
  for the names on it, `ui/measured.rs` for the cards of a distance and a rotation, `ui/notes.rs` for the layers' notes, `ui/top_bar.rs`,
  `ui/side.rs` for the four buttons at the right with the panels and cards that open, `ui/menus.rs` for what's in those, on a computer and
  a phone alike, `ui/rows.rs` for the lines, switches and buttons they're made of, `ui/icons.rs`, `ui/dock.rs` along the bottom,
  `ui/satellite.rs` for the clouds' key and their view's own bar, and the other panels. `ui/pieces.rs` has
  the text styles, surfaces and small marks they share, and says times in words. `ui/card.rs` is the small card that the measuring tools, storm
  cells, stations, wildfires and hurricanes share, and `ui/scenes.rs` has the made-up states that pictures start from.
- `ui/phone.rs` puts the screen together on a phone instead, over the same map, and nothing in it is only for Android. `ui/phone/tabs.rs`
  has the bar and the buttons that stay, `ui/phone/timeline.rs` and `ui/phone/colors.rs` the timeline and the colours in it, and
  `ui/phone/finger.rs` what's under a finger. `ui/phone/sheets.rs` is what slides up, mostly with what `ui/menus.rs`
  has in it: `ui/phone/sheets/saved.rs` has the saved places, and `hour.rs` asks before fetching the clouds' hour. `ui/phone/panels.rs` has the tools with panels of their own,
  `ui/phone/warned.rs` the warnings, and `ui/phone/parts.rs` what those share. `ui/phone/scenes.rs` has the states for pictures.
  `DOPPLER_PHONE=1` draws it with `--snap` on a computer, for instance with `--scene phone-radar --size 411x918`, and
  `1.5` in place of `1` makes the words that much larger, as a phone's settings can. The app on a computer never shows it.
- `theme.rs` holds the colours of the controls and of the dark, white and satellite maps.
- `check.rs` is a small app of its own, the *Map check*, and never part of Doppler. It puts a phone's graphics chip through
  everything the map can draw, and writes a report of the driver, its limits, its speed and its errors.

Storm-relative velocity takes off the motion given in the selected or nearest warning. Without one it
uses the wind the radar measures between 1 and 6 km up, and says so.

On a Mac, finding your location needs the bundled app: macOS doesn't offer it to one run with `cargo run`.
Alerts for saved places also need the bundled app, with Doppler running and the Mac awake. Closing the
window leaves it running; quit it with ⌘Q.

On Windows, closing the window leaves Doppler running only while it has saved places to watch and may notify you. Its icon
is then by the clock, perhaps behind the arrow there: click it for the window, right-click it to quit, and point at it to see
whether warnings are getting through. Without places, or without that icon, closing the window quits. If something goes
wrong, `Doppler log.txt` beside the app says what, with the Windows version and graphics card but never your location or places.

`tools/build_basemap.py` rebuilds the map in `assets/` from US Census and Natural Earth data, both in
the public domain. `uv run tools/build_basemap.py <download-dir> names` rebuilds only the county names and
interstate numbers.

## Maps

Doppler needs no key or account for its maps.

- Streets come from [OpenFreeMap](https://openfreemap.org), which serves OpenStreetMap data in the
  OpenMapTiles layout.
- Satellite photos come from the USGS's National Map. Close up they give way to the USDA's sharper NAIP
  photos, through Microsoft's Planetary Computer, which cover the lower 48 states and parts of the islands.
  Microsoft offers that service as it is and may change it. Without it the USGS's photos stay. Outside the
  US, and in Alaska, there are only blurred ones.

The credits in the corner of the map are part of the terms. Asking for tiles tells these services roughly
where you're looking, as any online map does.

## Website

`web/` is the landing page, built with Nuxt.

```sh
cd web
pnpm install
pnpm dev
```

`pnpm generate` writes a static site to `web/.output/public`.

Do not rely on Doppler as your only source of warnings.
