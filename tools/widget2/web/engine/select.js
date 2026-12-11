// Every row list and every interactive count the page shows comes from here,
// the same function that picks the rows, so a count and its rows cannot
// disagree. Fact counts come from the record; no theme computes a count.

/** The cycles the Flow cursor walks: the track's marks, oldest first. */
export const flowMarks = (flow) => flow?.cycles ?? [];

/** Where a cycle sits in that walk, or -1. */
export const flowIndex = (flow, id) => flowMarks(flow).findIndex((c) => c.id === id);

/** The chain rows the Flow pane draws: the record's first findings, as exported. */
export const chainRows = (flow) => flow?.chain ?? [];
