# Reading i-dream: what to look at, and what to ignore

i-dream watches how Claude works with you, finds the mistakes that keep coming back, and turns them into fixes (hooks, hints, backlog proposals). The widget and dashboard are windows onto that loop. Most of what they show is the machinery; you only need a few parts of it.

## The loop in one line

```
your sessions ──► signals ──► weekly review ──► your answers ──► fixes ──► did it drop?
 (atone, pins,     20 sources   7 named           agree / note     proposals,   per-mistake
  proposals...)    read daily   problems/week     on one page      hints,hooks  weekly counts
```

Everything on screen is one of these stages, with how fresh it is.

## What you actually do

1. **Tuesday: answer the weekly page.** The menu bar shows an amber dot and a count when a page waits on you, even while something else is broken. Open it, untick fixes you don't want, add a note where you have an opinion, Submit. Untouched items count as agreed. Notes travel with the proposal.
2. **When something is red, open it once.** The menu names each broken thing in plain words, and a click opens the pane that explains it. The same words stand at the top of that pane.
3. **Nothing else is required.** The daily read and the weekly page run on their own, inside the gcc daily run. Hints reach your interactive sessions as `[i-dream:xxxx]` lines.

## The menu (the two-second view)

It opens with the answer and keeps the machinery below it. Resting on the icon shows the headline and the next run without a click.

| Part | What it tells you |
|---|---|
| Headline | One line, worst first: broken, for you, paused, to look at, or all is well. The week's dreaming stands beside it, a bar a day |
| Needs someone | The weekly page when one waits, and anything broken, each opening the pane that explains it. Not drawn when there is nothing |
| New since | What changed since you last looked. Point at one for its cause |
| Sources, findings, fixes | What i-dream holds; each number opens its pane |
| Do fixes work | Mistakes that came up less in the two weeks after a fix, beside mistakes that never had one. Mistakes fade on their own, so only the gap between the two bars counts for a fix |
| Runs on its own | The daily run, its second try and the Tuesday run. **Run early** asks first, because those jobs spend your Claude usage. Open a row for its command and log |
| Notes | Things worth knowing that need nothing from you: a rising mistake with no gate, an error burst that has ended, a build in progress |

## The dashboard (the minutes view)

Open it from the menu's footer, or with `i-dream dashboard`. Its look is yours to pick in Settings: Librarium, Star Atlas, Survey or Culture, each in dark and light. A dot in the sidebar marks a pane with something broken (red) or waiting (amber).

- **Flow** is home. Chips beside the title name what is broken. Below them stand the loop's seven stages with counts and ages, the week's cycles, the latest cycle in words, and the first findings with where each one went.
- **Ledger** lists every input source, with when it was last written and last read. Use it only when something is red or stale.
- **Patterns** is the pattern map. Point at a category to light its region; click a pattern to read it. It is i-dream's working memory, not something you need to act on.
- **Reader** holds past weekly runs and their evidence. Use it when you want to know why a finding appeared.
- **Landing** is the long answer to "is any of this working": the two bars, how many mistakes were recorded each week, every named finding and where it landed, and a table of every mistake with last week against this week. The weekly moves follow how much was recorded, so read them against those bars.

## Settings

⌘, opens the Settings window from the menu or the dashboard. The dashboard's own Settings page has the same controls. Settings holds when the daily run starts and stops for usage, the modules, the usage guard, and the window's size, appearance and look. A control works at once unless a tag beside it says otherwise. The usage guard holds automatic cycles near your Claude usage limit, but only when your account-wide usage gate script is missing. While that script exists, it holds paid runs and nothing holds the free cycle, so Settings says the guard is inactive and disables its switch and fields. They stay visible so you can see what they would be.

## Getting around

Each pane says what it is in one line; "about this view" beside the title explains the rest and defines its words. Under Lists, every kind of item has its own searchable list (changes, proposals, hints and nudges, intentions, insights, sessions, evidence, armed gates, cycles and runs). Open a row to see its facts, the ids it points at as links, and an Open in Claude line that copies a ready prompt.

| Key | Does |
|---|---|
| ↑ ↓, or j k | move, in the menu too |
| return / esc | open / close; in a search, esc clears it first |
| ⌘K | search everything |
| ⌘F, or / | search this pane |
| ⌘1 to ⌘5 | Flow, Ledger, Patterns, Reader, Landing |
| ⌘[ and ⌘] | back and forward |
| ⌘+ ⌘− ⌘0 | text size, or the map's zoom on Patterns |
| ⌘, | settings |
| ⌘/ | every key that works here |

The menu bar number counts changes you have not seen yet; the dropdown lists each with its cause. Details: `docs/38-dashboard-power-user.md`.

## Words you'll see

- **Signal**: one event from a source (a recorded mistake, a pin, a proposal).
- **Pattern / association**: what keeps happening, and what goes with what. Internal.
- **Finding**: a problem the weekly review named for you.
- **Landing**: what was done about a finding (filed, armed, already-filed, declined).
- **Hint / nudge**: a short reminder injected into a live session, on your prompt or before a tool call.
- **Shadow / candidate / live**: a hint's trust level. Only live ones are shown to Claude.
- **Gate candidate**: a mistake that keeps coming back with no fix in place, so it needs a hook more than a reminder.

## Commands worth knowing

- `i-dream status`: alive or not, one screen.
- `i-dream verify`: the checks behind the menu's broken items.
- `~/.claude/scripts/daily-run/gcc-daily run`: run whatever today still owes.
- `i-dream widget restart`: if the menu bar item misbehaves.
