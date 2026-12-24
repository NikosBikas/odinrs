---
name: OdinRS
description: Flash Samsung devices with everything checked first and the result never in doubt.
colors:
  accent-blue: "#1d5bd8"
  accent-blue-hover: "#1747a8"
  accent-blue-on-dark: "#8db4ff"
  accent-cyan: "#0b6a86"
  accent-cyan-on-dark: "#6ccbe4"
  accent-violet: "#6b40cf"
  accent-violet-on-dark: "#bda6ff"
  accent-pink: "#a82f78"
  accent-pink-on-dark: "#f29bcf"
  accent-graphite: "#4b5260"
  accent-graphite-on-dark: "#c6cbd5"
  pass: "#12743c"
  pass-on-dark: "#5fd08e"
  fail: "#b42c23"
  fail-on-dark: "#ff9087"
  caution: "#7a4e00"
  caution-on-dark: "#f2bd5a"
  caution-ground: "#fdf6e6"
  caution-ground-dark: "#2a2517"
  ground: "#ffffff"
  ground-dark: "#17181b"
  tint: "#f5f6f8"
  tint-dark: "#1f2125"
  field-dark: "#232529"
  hairline: "#e4e6ea"
  hairline-dark: "#303338"
  edge: "#8b919d"
  edge-dark: "#737985"
  ink: "#16181d"
  ink-dark: "#ececee"
  ink-quiet: "#626977"
  ink-quiet-dark: "#9ea3ad"
typography:
  heading:
    fontFamily: "Geist, system-ui, sans-serif"
    fontSize: "16px"
    fontWeight: 500
  title:
    fontFamily: "Geist, system-ui, sans-serif"
    fontSize: "15px"
    fontWeight: 500
  body:
    fontFamily: "Geist, system-ui, sans-serif"
    fontSize: "14px"
    fontWeight: 400
  label:
    fontFamily: "Geist, system-ui, sans-serif"
    fontSize: "14px"
    fontWeight: 500
  small:
    fontFamily: "Geist, system-ui, sans-serif"
    fontSize: "13px"
    fontWeight: 400
rounded:
  control: "5px"
  swatch: "6px"
spacing:
  button-gap: "8px"
  row-gap: "13px"
  page-y: "14px"
  page-x: "20px"
components:
  button-primary:
    backgroundColor: "{colors.accent-blue}"
    textColor: "{colors.ground}"
    typography: "{typography.label}"
    rounded: "{rounded.control}"
    padding: "5px 12px"
    height: "30px"
  button-primary-hover:
    backgroundColor: "{colors.accent-blue-hover}"
  button-primary-risky:
    backgroundColor: "{colors.fail}"
  button-secondary:
    backgroundColor: "{colors.ground}"
    textColor: "{colors.ink}"
    typography: "{typography.body}"
    rounded: "{rounded.control}"
    padding: "5px 12px"
    height: "30px"
  button-secondary-hover:
    backgroundColor: "{colors.tint}"
  file-row:
    textColor: "{colors.ink}"
    typography: "{typography.body}"
    height: "40px"
  file-row-hover:
    backgroundColor: "{colors.tint}"
  notice:
    backgroundColor: "{colors.caution-ground}"
    textColor: "{colors.ink}"
    rounded: "{rounded.control}"
    padding: "7px 10px"
  text-field:
    backgroundColor: "{colors.ground}"
    textColor: "{colors.ink}"
    rounded: "{rounded.control}"
    padding: "6px 8px"
    width: "190px"
  swatch:
    rounded: "{rounded.swatch}"
    size: "22px"
---

# Design System: OdinRS

## Overview

**Creative North Star: "The Checklist"**

OdinRS works like a preflight checklist. One line per item, everything verified before anything happens, and a plain result at the end. Odin's own slots are the list, so people who know Odin feel at home and first-timers can follow it from top to bottom.

It is minimal on purpose. An earlier version had a tall coloured status band, a permanent guide sidebar and boxed rows, and the owner found it bulky. Guide, Log and Options were later a narrow side panel that squeezed the list, and the owner found that odd. Then jobs piled up on one page beside two sets of tabs, and it was hard to find anything. Now there is one row of pages, with one job on each. None of these come back.

**Key Characteristics:**

- One row of pages, a status line, one list and one row of actions.
- Neutral grounds, with one accent for what can be pressed or is connected.
- Green, red and amber only ever mean PASS, FAIL and risk.
- Flat: hairlines and tints, no shadows.
- The same layout in light and dark, from 760 x 560 up to a full screen.

## Colors

Neutral grounds with a single accent. Names ending in `-on-dark` or `-dark` are the dark theme's values.

### Primary

The accent marks what can be pressed and what is connected. It is blue unless the person picks another in Options. Each accent has one value behind white text and one for text and lines on dark.

- **Connection Blue** (#1d5bd8, on dark #8db4ff): The default accent. Behind white text in both themes, and as text and lines on light.
- **Pressed Blue** (#1747a8): The primary button under the pointer.
- **Cyan** (#0b6a86, on dark #6ccbe4): Optional accent.
- **Violet** (#6b40cf, on dark #bda6ff): Optional accent.
- **Pink** (#a82f78, on dark #f29bcf): Optional accent.
- **Graphite** (#4b5260, on dark #c6cbd5): Optional accent.

### Tertiary

Outcomes and risk only.

- **Pass Green** (#12743c, on dark #5fd08e): PASS, written and verified.
- **Fail Red** (#b42c23, on dark #ff9087): FAIL, and the Write button when the plan is risky.
- **Caution Amber** (#7a4e00, on dark #f2bd5a): Stopped, incomplete and risky.
- **Caution Ground** (#fdf6e6, on dark #2a2517): Behind a warning.

### Neutral

- **Ground** (#ffffff, on dark #17181b): The window.
- **Tint** (#f5f6f8, on dark #1f2125): Hovered and current rows.
- **Hairline** (#e4e6ea, on dark #303338): Lines between rows.
- **Edge** (#8b919d, on dark #737985): Outline of fields and tick boxes.
- **Ink** (#16181d, on dark #ececee): Text.
- **Quiet Ink** (#626977, on dark #9ea3ad): Secondary text.
- **Night Field** (#232529): Text fields and tick boxes on dark. On light they use Ground.

### Named Rules

**The Reserved Colours Rule.** Green, red and amber mean PASS, FAIL and stopped or risky. They are never decoration and never offered as accents.

**The Never Colour Alone Rule.** Every state also has a word or an icon. Cover the colours and it must still be clear.

## Typography

**Body Font:** Geist, bundled in Regular (400) and Medium (500). There is no display or monospace face in the app.

### Hierarchy

- **Heading** (500, 16px): The question a screen answers, such as what will be written.
- **Title** (500, 15px): The status line only.
- **Body** (400, 14px): Text, buttons and file names.
- **Label** (500, 14px): Slot names, entry names and the chosen tab.
- **Small** (400, 13px): Secondary text, sizes and the log.

**The Sixteen Pixel Rule.** Nothing in the app is larger than 16px. Weight and position make the hierarchy, not size.

The website uses the same two weights at reading sizes: 16px text, and headings up to 3.25rem.

## Layout

- **Structure:** one row of pages, a status line, one list, one row of actions at the bottom. The list is Odin's slots, one line each.
- **Pages:** Flash, Back up, Restore and Device on the left; Guide, Log and Options on the right. This is the only navigation. One job per page, and a new feature goes on the page of its job, never on all of them. While a flash is under way, the page of the other kind of flash is disabled.
- **Grid:** 20px at the sides and 14px above and below. Slot names take 78px and page entry names take 150px, so content lines up in a second column.
- **Size:** the window opens at 760 x 560 and does not get smaller than that. In a larger window the content stays 900px wide in the middle. Controls are 30px high, file rows 40px and plan rows 29px.
- **Title bar:** on macOS it is part of the window: no title and no strip, just the window buttons on the ground above the row of pages. Windows and Linux draw their own, in the chosen theme.
- **Website:** up to 1040px wide. Two columns become one below 820px.

## Elevation & Depth

Nothing floats.

**The Always Flat Rule.** No shadows anywhere. Rows are parted by hairlines, and state is shown by a tint.

## Shapes

Gently rounded controls, fields, notices and row highlights (5px), and colour swatches (6px). Rows have no box, only a 1px hairline below. Icons are drawn as lines in one style. The website rounds pictures and its warning block a little more (10px).

## Components

### Buttons

Plain and direct, 30px high.

- **Primary:** the accent with white Medium text, at least 84px wide. One per screen. It darkens by 22% under the pointer and fades to 55% when disabled. It turns Fail Red when the plan is risky.
- **Secondary:** the ground with a hairline outline. The tint appears under the pointer.
- **Focus:** a 2px accent ring outside the button.

### Status line

The signature part. A dot, a 15px title and a line of detail. PASS, FAIL and stopped replace the dot with an icon and colour the title. While writing, the title carries the percentage and a 3px line fills along the lower edge.

### File rows

Odin's slot on the left, then its file. The whole row opens the picker. Empty rows explain the slot and say Choose. Filled ones show the checksum result, the size and a remove button.

### Tabs

Text with a 2px accent line under the chosen one, which is also Medium weight. Under the pointer the others brighten and get an Edge line, never a fill, because a fill would hug the text.

### Notices

Caution Ground, a warning icon and Ink text. When an answer is needed, the text is the label of a tick box.

### Entries

Used by Guide and Options. A Medium name on the left, text or a control on the right, a hairline below.

### Choices and swatches

Side by side. The chosen option has a 1.5px accent outline and Medium text. The chosen swatch has a white tick and its name beside the row.

### Text fields

An Edge outline, 190px wide, with its own name as the hint. Never a made-up or real value, which looks filled in.

## Do's and Don'ts

### Do:

- **Do** give every irreversible write its own tick box beside the file that causes it, repeat it above the list on the review screen, and turn the Write button red (#b42c23).
- **Do** keep the status line visible on every page, including during a write.
- **Do** make everything reachable by keyboard, with a 2px focus ring in the accent.
- **Do** put a new page on the list's grid: name on the left, content on the right, hairlines between.
- **Do** define colours in `src/gui/widgets.rs`, the only place that holds them for the app.

### Don't:

- **Don't** bring back the tall status band, the permanent sidebar, the side panel or boxed rows.
- **Don't** add pop-ups or extra steps. There is one review step before writing.
- **Don't** hide a risk. A warning may be quiet, but it is always on screen.
- **Don't** put two filled buttons on one screen.
- **Don't** use shadows, gradients or Samsung logos and artwork.
