# The learning book

The pages of Help → Learning book. They are part of the program (`src/learning_book.rs` lists them in reading order) and written for people who have never made music on a computer.

One file per page:

- `# Title` (first line), `## Section`, `- ` and `1. ` lists, `> ` a tip, `**bold**`
- `` `Name` `` a name as it stands in the window. A test looks for it in the source, so a renamed button has to be renamed here, too.
- `{key:id}` the user's keys of a command (`id` as in `keymap::COMMANDS`)
- `=> Command` a "Try it" button (name as in the command search)
- `-> page` a link to another page
- `|Kick x...x...` a row of steps (16 = one bar)
- `!name` a drawing: `window`, `signal`, `envelope`, `filter`, `grains`
