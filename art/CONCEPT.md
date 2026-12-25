# Art concept: the switchboard

**Job:** every Apache OpenDAL service becomes a Laravel-style disk.

**Metaphor:** a telephone operator's switchboard. Each jack is a real OpenDAL scheme name
(`s3`, `azblob`, `sftp`, `webdav`, `gdrive`, `hdfs`...). One pink patch cord runs from the `gcs` jack
to a plug labelled with the real call from the README, `laravel_storage_opendal::disk("media")`.
Moving the disk to another backend means moving the cord, not your code.

- **Concept family:** technical line drawing of an object (switchboard / patch panel)
- **Layout:** title left, panel top right tilted -1.1°, cord dropping out of the panel to a plug and the code
- **Display face:** Familjen Grotesk (OFL). Code: IBM Plex Mono (OFL). Note: Caveat (OFL)
- **Palette:** Riso pink + teal (`#FF48B0`, `#00838A`, paper `#FBFAF6`); dark: `#0F1B1C`, `#5FC7C9`, `#FF5CBA`. Solid strokes only
- **Medium:** hand-coded SVG, rendered with headless Chrome (`source/gen.py`). No AI images
- **Human touch:** the panel sits a degree off level, each jack is jittered a pixel, and a handwritten note says "gcs today, sftp tomorrow, same cord"
- **The opinionated choice:** only one jack is patched; the other twenty sit empty to show what's available
- **Brown scan:** 0 brownish pixels on every PNG (2026-12-25)
