# How the star map finds its place

The app compares the stars of a picture with a catalogue and finds the direction, the scale and the bending of the lens. Everything runs on the device. No position, time or lens is necessary.

## Method

1. **Catalogue.** 41,000 stars to magnitude 8 are a part of the program. 77,000 fainter ones are in a second file. The web app loads it only for a small field, or when the first file does not fit. Sources and licences: [NOTICE.md](../core/src/starmap/data/NOTICE.md).
2. **Triangles.** For a wide lens, angles on the sky are not distances in the picture. So the solver goes through all focal lengths in steps of 4.5 %, turns the brightest stars into directions, and looks up their triangles in a table. Both hands are tried, because some pictures are mirrored.
3. **Growing fit.** Each candidate gets more stars, step by step, together with a better focal length, middle and bending.
4. **Chance.** The solver calculates how many equally good answers chance would give for all candidates that it tried. It accepts an answer only below one in a million.

A session knows its camera from the stack. That makes the search faster. Star trails use the measured stars of the reference photo.

## Tests

Synthetic skies from the catalogue, made by a separate projection, 200 random directions and rotations for each line (100 with the faint stars). An answer is right when no point of the sky in the picture is more than 1.5 % of the width off. The usual largest error is a few pixels.

The pictures have 12 megapixels. "Easy" has 0.4 px of noise, 10 % of the stars missing and 5 % false ones. "Hard" has 4 % bending, 1 px of noise, 0.5 magnitudes of error, 30 % of the stars missing, 40 % false stars, and a landscape with 24 lamps on 40 % of the picture.

| Diagonal of the field | Easy | Hard | Hard, focal length known |
|---|---|---|---|
| 120° | 100 % | 100 % | 100 % |
| 100° | 100 % | 90.5 % | 99.5 % |
| 75° | 100 % | 93 % | 99.5 % |
| 50° | 100 % | 83.5 % | 97 % |
| 30° | 100 % | 96 % | 99.5 % |
| 20° | 100 % | 87 % | 97 % |
| 12° | 100 % | 96.5 % | 98 % |
| 8°, faint stars | 100 % | 93 % | |
| 6°, faint stars | 100 % | 80 % | |
| 5°, faint stars | 100 % | 49 % | |

These lines had no wrong answer. A picture that is cut 15 % off its middle gave 2 of 200 answers with the right place but edges that were 240 and 350 px off.

400 fields that do not exist (random stars, clumps, rows of lamps) gave no answer, and 50 more gave none with the faint stars.

## Limits

- No test with real photos yet.
- A fisheye lens, and star trails in a picture without its session, do not work.
- A field below 5° works only when the file holds a position. The app says so. For a stack, the position comes from the photo that sets the geometry. Two or more bright stars that fit by less than 1 % chance confirm it. They also correct a small shift, and an axis with the wrong direction, as some telescopes write it. Without enough stars, the position of the file stays unchecked.
- A town with 42 lamps brighter than most stars: 73 %.
- The positions are for the year 2000, without the motion of the stars. Alpha Centauri is 1.6 minutes of arc off in 2026.
- Galaxies are circles, because the source has no angle for them.
