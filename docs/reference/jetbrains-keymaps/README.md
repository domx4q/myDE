# JetBrains keymaps

`$default.xml` and `Default for XWin.xml` are unchanged copies from IntelliJ IDEA Community
(Apache License 2.0):

- repository: https://github.com/JetBrains/intellij-community
- commit: `14e2fff0a9b351e49e1b4d0fded5d261ba235738`
- path: `platform/platform-resources/src/keymaps/`

Both are built into `myde` (crate `myde-keymap`); license and NOTICE text ship in
`THIRD-PARTY-LICENSES.txt` (source: `dist/licenses/intellij-keymaps.txt`). myDE's own changes
live in `crates/myde-keymap/keymaps/myde.xml`, layered on top.

`user-windows-copy.xml` is the author's own keymap.
