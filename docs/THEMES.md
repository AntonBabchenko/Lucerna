# Making a theme

[Русская версия](THEMES.ru.md)

A Lucerna theme is one small `.json` file: colours for light mode, colours for
dark mode, and a few choices about shape. It holds no code, no images and no
links, so a theme from someone else cannot run or download anything.

Add one in **Settings → Appearance → Style → Import theme…**. Lucerna keeps its
own copy, so you can delete the file you picked.

Start from [`themes/example.json`](themes/example.json), change it, and import it
again. When a theme with the same name is already there, Lucerna offers to replace
it.

## The file

```json
{
  "lucernaTheme": 1,
  "name": "Deep forest",
  "author": "Your name",
  "dark": {
    "colors": {
      "page": "#10201b",
      "accent": "#f2c14e",
      "onAccent": "#231a00",
      "accentText": "#ffd98a"
    }
  },
  "shape": { "corners": "square" }
}
```

| Key | Needed | What it is |
|---|---|---|
| `lucernaTheme` | yes | The format version. Always `1` for now. |
| `name` | yes | Shown in Settings. 1 to 60 characters. |
| `author` | no | Shown beside the name. Up to 60 characters. |
| `light`, `dark` | no | `{ "colors": { … } }` for that mode. |
| `shape` | no | Corners, buttons and the heading font, below. |

At least one colour or one shape setting is needed. Everything you leave out stays
as in the Classic style, in the same mode: a file with only `dark` colours changes
only dark mode. Whether Lucerna is light or dark stays the user's own setting.

## Colours

A colour is written `#rrggbb`. Short forms, names and transparency are not
accepted. A colour name Lucerna does not know is ignored, and the import dialog
lists it, which also catches typos.

| Name | What it paints |
|---|---|
| `page` | The background behind everything |
| `surface` | Cards, panels, dialogs, fields |
| `surfaceHover` | A row under the pointer, quiet boxes |
| `surfaceMuted` | The strongest neutral fill |
| `controlTrack` | The groove of a switch with several options |
| `controlThumb` | The chosen option in it |
| `text` | Main text |
| `textSecondary` | Secondary text |
| `textMuted` | Hints, details, placeholders |
| `border` | Thin lines between things |
| `borderEmphasis` | Outlines of fields and buttons |
| `borderStrong` | An outline that has to be seen, such as a drop area |
| `focusRing` | The outline of what the keyboard is on. Follows `accent` if left out |
| `accent` | Main buttons, chosen things |
| `onAccent` | The label on a main button |
| `accentText` | Links and accent words |
| `accentSoft` | The pale box behind accent text |
| `success` | The Play button, "running" |
| `onSuccess` | The label on it |
| `successText` | "Done" words |
| `successSoft` | The box behind them |
| `danger` | Stop and Delete buttons |
| `onDanger` | The label on them |
| `dangerText` | Error text |
| `dangerSoft` | The box behind it |
| `warningText` | Warnings |
| `warningSoft` | The box behind them |
| `relation` | "Required by" marks in a mod's dependencies |

If you choose a light `accent`, such as yellow, set a dark `onAccent` with it: the
label on main buttons is white unless you say otherwise. The same goes for
`success` and `danger`.

## Shape

| Key | Values | What it changes |
|---|---|---|
| `corners` | `rounded`, `square` | Every corner except pills, dots and the Microsoft sign-in button |
| `buttons` | `flat`, `raised` | A bevel on solid and outlined buttons |
| `headingFont` | `system`, `pixel` | Dialog titles, the profile name and the Lucerna name. The pixel font has Latin and Cyrillic letters and makes these headings larger, where it is sharp |

A value that is not in this table is an error, not a guess.

## Readable text

When you import a theme, Lucerna measures the contrast of its text and says what is
hard to read. Text should reach 4.5, outlines and marks 3. These are the WCAG AA
levels.

You can use such a theme anyway. Lucerna then shows it and asks "Keep this theme?".
With no answer in 15 seconds the previous look comes back, so turning on a theme
with invisible text cannot lock you out. This happens when a theme is turned on in
Settings. Editing Lucerna's own copy of a file by hand skips it.
