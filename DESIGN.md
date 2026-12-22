# OdinRS design

Minimal on purpose. An earlier version had a tall coloured status band, a permanent guide sidebar and boxed rows;
the owner found it bulky. Don't bring those back.

- **Structure:** a status line, one list, one row of actions. Odin's slots, one line each, separated by hairlines.
- **Hidden until asked for:** Guide, Log and Options open a side panel from the top right.
- **Colour:** neutral grounds. Blue marks what can be pressed and what is connected. Green, red and amber appear only
  for PASS, FAIL and stopped or risky. The values are in `src/gui/widgets.rs`, the only place that defines them.
- **Type:** Geist Regular and Medium. 14 for text, 13 for secondary text, 15 and 16 for titles. Nothing larger.
- **Size:** opens at 680 x 500, works down to 560 x 420. Controls are 30 high, file rows 40.
- **Progress:** a thin line under the status, plus the percentage.
- **Risk:** every irreversible write has its own tick box beside the file that causes it, and is repeated above the
  list on the review screen. "Write" turns red. These may be quiet, but never hidden.
- **Keyboard:** everything can be reached and shows a 2 px focus ring.

`site/` follows the same rules.
