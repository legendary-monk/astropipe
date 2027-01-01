# Guide

What the app can do and how to use it. Overview: [README.md](../README.md).

## Use

1. The start page has two ways. "Stack photos" opens the stacker: select all photos of one session (RAW, FITS, TIFF or JPEG). "Edit a picture" opens one picture in the editor: JPEG, PNG, TIFF, FITS or RAW (DNG). A stack in TIFF or FITS keeps the most detail.
2. After a stack, compare the picture with one of its photos. Then continue in the editor, or download a TIFF: 16-bit and ready to view, or 32-bit linear for other programs. The editor gets the full 32-bit stack without a file.
3. Choose "Stretch by hand" for a dark stack, or start from an automatic look.
4. Make passes until the picture is right. Then use layers, actions and crop.
5. Save as JPEG, 16-bit TIFF, or as unedited 32-bit TIFF or FITS for other programs. The unedited files also hold the colour and noise data of the camera, so the app opens them with the same look as the fresh stack. When another program changes the pixels, the app ignores this data.

The editor is designed for a tablet and a desktop browser. It also works on a phone.

### Stacking

| Result | Use |
|---|---|
| Automatic | Finds out if the photos show a landscape |
| Sky | Milky Way, nebulae, galaxies, star clusters |
| Sky and landscape | Both sharp, without a hand-made mask. Paint a line to correct the border |
| Star trails | Lines without gaps above a sharp landscape, with an optional comet effect |

No settings are necessary. While the app works, the picture grows on the screen with the measured values of each photo, the fall of the noise and the path of the stars. After it, a table shows star width, roundness, sky, noise, stars and weight of each photo. There you leave photos out, choose the base photo, and stack again without a new measurement. Exact settings: outlier limits, size (half, full, or double with drizzle), star width and weights.

**Dark, flat and bias photos** have their own buttons below "Choose photos". Add them first, because the stack starts when you choose the photos. You can also add or change them later under "Stack again". FITS files of astronomy cameras name their kind, so you can choose or drop the whole folder and the app sorts it. A dark with another ISO is not used, and the flats still count. With bias photos, a dark with another exposure time is adapted. A note tells what was not used, and why.

Method and measurements: [docs/stacking.md](stacking.md). Comparison with Siril, DeepSkyStacker, ASTAP and Sequator: [bench/README.md](../bench/README.md).

### Stretch in passes

A faint object needs many small stretches. Each pass works on the result of the pass before it.

1. Open Levels, Curves or Hyperbolic. The histogram shows the input of this pass, with zoom into the shadows.
2. Set the pass. The picture shows the result, and the panel shows how much is lost to black and white.
3. Press "Apply and next pass". Repeat.

A steep stretch makes colours pale. The switch "Keep the colours" holds them, and it is on at the start. All passes stay in a strip below the picture. Open an old pass to change it; the later passes are calculated again. You can save levels, curves and hyperbolic settings as presets, and a full set of passes and layers as a look for other pictures.

| Pass | Controls |
|---|---|
| Levels | Black, midtone, white and output, for all colours or one; sky, grey and white picker; automatic |
| Curves | Points with typed values, arcsinh presets, one curve per colour |
| Hyperbolic | Generalised hyperbolic stretch: strength, centre, and protection for shadows and highlights |

### Tools for astrophotography

| Tool | Why a general photo editor does not have it |
|---|---|
| Light pollution removal | Fits the sky glow and ignores nebulae |
| Haze removal | In a wide picture, the star map tells the app where the Milky Way is. Everywhere else the sky is made even, so grey and coloured patches go away. It works by itself a moment after the picture opens. Zero brings the haze back. When the Milky Way fills most of the picture, there is too little dark sky to measure the haze. The slider is then off and says so |
| Dark corner repair | Learns the lens loss from the sky, without flat frames. It is on by itself only for a photo from a lens of 60 mm or shorter |
| Colour | Balanced on the stars, not on grey objects. In a wide picture the app finds the place on the sky and compares about 200 stars with their known colours. In a small field, or when the place stays unknown, the average star counts as white |
| Faint detail | Curve that lifts nebulae and keeps star colours |
| Histogram | Black point, midtone and white point per colour, on 32-bit values, with zoom into the shadows |
| Nebula contrast, bright cores | Work between the stars, so stars get no dark rings |
| Star size, star brightness | Act on stars only. Zero brightness removes them, 100 keeps them as recorded, and more lifts the faint ones while the sky stays dark. The automatic look uses 150 |
| Landscape brightness | Acts on the ground only |
| Layers | Masks that find stars, nebulae or empty sky by themselves |

Nothing is invented: there is no generative AI. Two tools are decoration and say so: the star spikes layer draws rays, and star glow adds halos.

### Tools on the picture

Four tools stand at the left. Two fingers always move and zoom the picture, and a short tap with two fingers is "Undo".

| Tool | How it works |
|---|---|
| Crop | Drag a corner or an edge, or drag inside to move the frame. "Straighten" turns the picture by up to 15 degrees, and the frame gets smaller so that no black corner is left. The crop removes nothing: open the tool again to change it |
| Pick colour | Tap a colour, or drag: a magnifier shows the exact pixel with its red, green and blue values. The panel names the colour and shows it before and after your change. Saturation, hue, brightness, contrast, blue to orange and green to magenta change this colour and colours like it, everywhere in the picture. "Range" and "Soft edge" say how many similar hues change too, and "Show selection" shows them. Drag the square to take another pixel; the sliders stay |
| Edit point | Tap a place. A circle appears, and the sliders change only what lies inside it. Drag the point to move it. Pinch inside the circle, drag its handle or use "Circle size" to change its size, and "Soft edge" to change its border. Tap elsewhere for one more point. "Only colours like the centre" leaves other colours in the circle alone, and "Outside the circle instead" changes everything else |
| Paint area | Paint with the brush or draw with the lasso, then move the sliders. Only the painted area changes |

Each picked colour, edit point and painted area is a layer, so you can change or delete it later. Every place can be edited. In a grey place, saturation and hue have little to work with, and the panel says so: "Blue to orange" and "Green to magenta" add colour there, and "Make this area neutral" takes false colour out of the dim sky and leaves the nebula alone. A place that is burnt out to white holds no colour. When the picture is noisy, reduce the noise first, because stronger colours also show more grain.

The brightness of a picked colour stays the same while you change its saturation or hue. The app measures it as luminance after ITU-R BT.709, and compares colours in OKLCh by Björn Ottosson.

### Layers

Each pass is a layer. A layer changes the picture below it and stays open to change. It has a strength, a blend mode and a mask. The mask acts on everything, stars, bright stars, nebulae, empty sky or bright areas. You can also paint it with a brush or draw it with the lasso.

| Group | Layers |
|---|---|
| Light and colour | Levels, curves, hyperbolic, colour, picked colour, channel mixer, single colour |
| Clean | Gradient removal, noise and colour blotches, banding, blue halos |
| Nebula | Nebula (lifts, sharpens and colours it without the stars), bright core |
| Stars apart | "Stars away" takes the stars out and keeps them, "Stars back" returns them. All layers between the two change only the nebula |
| Shape | Sharpen or soften, stars (size, light, colour), star spikes |

Stars and nebulae need different stretches: what shows a faint nebula makes stars too large. The action "Edit without the stars" adds "Stars away" and "Stars back". Each new pass then goes between the two, and the stars keep their size and colour. "Stars back" has sliders for the brightness, the faint stars and the colour. Hide it to see the picture without stars. "Deep nebula, stars apart" adds these two with a stretch, core protection, local contrast and colour, and every step stays open to change. The stars are found by their shape, without a neural network: in very dense star fields some small ones stay.

In a wide picture, haze and town light can be as bright as the Milky Way, but only the Milky Way brings more stars. "Isolate the Milky Way" counts the faint stars in each part of the picture and finds the band with them. Beside the band, it takes the haze and its colour away. In the band, faint light gets more contrast. Each step is a layer that you can hide or change. Use it only when the picture shows the Milky Way. Without a clear band, it can leave patches at the edge or rings of the lens. A large faint nebula beside the band goes with the haze: hide "Haze beside the Milky Way" to keep it. Haze inside the band stays. Each layer can use the band as its area: choose "Milky Way" under "Acts on".

The colour layer changes all colours or only one, such as the reds of a nebula, and leaves the noise of the empty sky alone.

Actions add ready-made layers, such as "Enhance nebulae, reduce stars" or "Hydrogen (Ha) false colour". The history returns to any step, and a snapshot keeps a state by name.

Limits of this version: one picture at a time, so no exposure blending and no colour picture from separate filter files. The editor works on a small copy and shows the real pixels of the picture when you zoom in. Pictures above 26 megapixels are reduced.

More tools after the first stack:

| Tool | What it does |
|---|---|
| Follow a comet | You mark the comet in two photos. The comet and the stars are both sharp |
| Aligned photos | Saves each photo with the same position and brightness, for a time-lapse |
| Star map | Finds the place of the picture in the sky without a network, and draws constellations, names, nebulae and a grid |
| Deblur | Makes stars smaller and rounder, from their measured shape. Burnt stars keep their size. No neural network |
| Star glow | Decoration: a soft halo around bright stars |

Stacking needs up to 2 GB of free storage for 12 MP photos.
