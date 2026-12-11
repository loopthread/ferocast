# Ferocast icon kit

This directory is the single source of truth for the Ferocast mark. Everything
else in the project — web favicons, the PWA manifest, native app icons and the
Android TV banner — is exported from these vectors, so the mark only needs to be
edited here.

## Files

| File | Purpose |
|---|---|
| `icon.svg` | Rounded-square web master (1024 × 1024, transparent corners) |
| `icon-full.svg` | Full-bleed master for platforms that apply their own mask (native app icons, `purpose: "any"` PWA icons) |
| `icon-maskable.svg` | Full-bleed vector with the mark scaled into the Android maskable safe zone |
| `favicon.svg` | Small-size variant with heavier geometry for clarity at 16–48 px |
| `banner.svg` | 16:9 Android TV banner master, delivered at 1280 × 720, icon plus wordmark |
| `banner-background.svg` | Background layer of the adaptive TV banner |
| `banner-foreground.svg` | Foreground layer of the adaptive TV banner; keeps the logo inside the safe area |

Square icons use a `0 0 1024 1024` view box, banners use `0 0 1280 720`. Every
SVG is self-contained and carries accessible `<title>`/`<desc>` elements.

## Exports in the web app

`web/public` holds the rendered assets; regenerate them from this directory when
an SVG changes. `rsvg-convert` reproduces the checked-in files:

```sh
# PWA "any" icons, Apple touch icon and favicons
rsvg-convert -w 192 -h 192 icons/icon-full.svg      -o web/public/android-chrome-192x192.png
rsvg-convert -w 512 -h 512 icons/icon-full.svg      -o web/public/android-chrome-512x512.png
rsvg-convert -w 180 -h 180 icons/icon-full.svg      -o web/public/apple-touch-icon.png
rsvg-convert -w 192 -h 192 icons/icon-maskable.svg  -o web/public/maskable-icon-192x192.png
rsvg-convert -w 512 -h 512 icons/icon-maskable.svg  -o web/public/maskable-icon-512.png
rsvg-convert -w 16  -h 16  icons/favicon.svg        -o /tmp/favicon-16.png
rsvg-convert -w 32  -h 32  icons/favicon.svg        -o /tmp/favicon-32.png
rsvg-convert -w 48  -h 48  icons/favicon.svg        -o /tmp/favicon-48.png
# ImageMagick, keeping the 16/32/48 px entries
magick /tmp/favicon-16.png /tmp/favicon-32.png /tmp/favicon-48.png web/public/favicon.ico
```

`web/index.html` links the favicon set, Apple touch icon and manifest;
`web/public/site.webmanifest` declares the `any` and `maskable` PWA icons.

## Native and TV exports

Native app icons (Android adaptive layers, iOS asset catalog, Windows `.ico`,
macOS `.icns`) are generated in the client project from `icon-full.svg`. The
Android TV banner ships as `res/mipmap-*/banner.png` at mdpi 160 × 90, hdpi
240 × 135, xhdpi 320 × 180, xxhdpi 480 × 270 and xxxhdpi 640 × 360; render those
from `banner.svg`, and the 640 × 360 adaptive layer sources from
`banner-background.svg` and `banner-foreground.svg`.

## Design tokens

| Token | Values |
|---|---|
| Charcoal | highlight `#343A42`, base `#242A31`, depth `#171B20` |
| Crimson | highlight `#EF4158`, base `#D52843`, depth `#A91431` |
| Coral accent | highlight `#FF6578`, base `#F13B55`, depth `#DE2442` |
| Favicon coral accent | `#FF5368` |
| Theme / background | `#242A31` / `#171B20` |

The play triangle and the two dots use the coral accent; the ring and claw keep
the deeper crimson.
