"""Compare the sibling-and-restart citation probes with audited harness effects."""

from citations.history_audit import actual_tip, expected_rows


def committed_reads(rows, events, blocks):
    """Match readbacks immediately after the writer publishes an admitted block."""
    commits = {row[2]: (i, row) for i, row in enumerate(rows) if row[0] == "Commit"}
    heights = {target: height for height, target, *_ in blocks}
    checks = 0
    for submitted, read in zip(events, events[1:]):
        if submitted["kind"] != "LOAD_POW" or not submitted["accepted"]:
            continue
        if read["kind"] not in {"EXPECT_POW_TIP", "EXPECT_FINALIZED_TIP"}:
            continue
        value = actual_tip(read)
        # A template admission reports its mined hash in the separate tip read.
        target = submitted["audit_input"]["hash"] if submitted["audit_input"] else value
        if target not in commits:
            raise ValueError("missing citation commit for the independent tip read")
        position, row = commits[target]
        selected = row[5]
        if read["kind"] == "EXPECT_POW_TIP":
            if selected != value:
                raise ValueError("citation commit selected a different PoW tip")
        else:
            # This scene advances fin in this specific admission. Require the
            # lookup on the selected tip just before publishing the commit.
            lookup = ("Finality", row[1], selected, selected, row[4])
            if (selected != target or not position or value not in heights
                    or rows[position - 1][:5] != lookup
                    or rows[position - 1][-1] != f"{heights[value]}:{value}"):
                raise ValueError("citation lookup differs from the observed finality advance")
        checks += 1
    return checks


def check_citations(citations, readout, genesis):
    header = "Citation 1\n"
    if not citations.startswith(header) or not citations.endswith("\n"):
        raise ValueError("incomplete citation stream")
    lives = citations.split(header)[1:]
    expected = expected_rows(readout, genesis)
    if len(lives) != len(expected):
        raise ValueError("missing or extra citation lifetime")
    restart, events = readout
    first_block = next(e["audit_input"] for e in events
                       if e["kind"] == "LOAD_POW" and e["height"] == 1 and e["accepted"])
    restored = actual_tip(next(e for e in events
                               if e["index"] > restart and e["kind"] == "EXPECT_POW_TIP"))
    for life, (text, effects) in enumerate(zip(lives, expected, strict=True)):
        rows = [tuple(line.split()) for line in text.splitlines()]
        if any(not row or row[0] not in {"Bound", "TFC", "Commit", "Stake", "Boot", "Finality"}
               for row in rows):
            raise ValueError("unexpected citation record")
        projected = []
        blocks = []
        for row in effects:
            if row[0] == "PoW":
                block = row[1:5]
                projected.append(("Bound", *block))
                if not blocks or blocks[-1] != block:
                    blocks.append(block)
            elif row[0] == "BFT":
                projected.append(("TFC", *row[1:4]))
        actual = [row if row[0] == "Bound" else (*row[:3], row[4])
                  for row in rows if row[0] in {"Bound", "TFC"}]
        if actual != projected:
            raise ValueError("citation bindings or TFCs differ from audited effect order")
        if life == 0:
            boot = ("Boot", "0", genesis, genesis, "-")
            blocks.insert(0, ("1", first_block["hash"], first_block["parent"],
                              first_block["certificate"]))
            commits = blocks
        else:
            height, target, _, pointer = next(block for block in blocks if block[1] == restored)
            boot = ("Boot", height, target, target, pointer)
            commits = blocks[-1:]
        if [row for row in rows if row[0] == "Boot"] != [boot]:
            raise ValueError("boot citation differs from the observed tip")
        if [row[1:] for row in rows if row[0] == "Stake"] != blocks:
            raise ValueError("contextual citations differ from accepted or replayed blocks")
        published = [row for row in rows if row[0] == "Commit"]
        if any(len(row) != 6 for row in published) or [row[1:5] for row in published] != commits:
            raise ValueError("published citations differ from accepted blocks")
        life_events = [event for event in events if (event["index"] > restart) == bool(life)]
        if committed_reads(rows, life_events, blocks) != (1 if life else 2):
            raise ValueError("missing independent tip reads after citation commits")
        if life and next(i for i, row in enumerate(rows) if row[0] == "Boot") <= max(
                i for i, row in enumerate(rows) if row[0] == "TFC"):
            raise ValueError("boot was recorded before the retained decisions were replayed")


def controls(citations, readout, genesis):
    lines = citations.splitlines()
    bound = next(i for i, row in enumerate(lines) if row.startswith("Bound "))
    tfc = next(i for i, row in enumerate(lines) if row.startswith("TFC 0 "))
    sibling = next(i for i, row in enumerate(lines) if row.startswith("Bound 1022 "))
    other = next(row for row in lines[sibling + 1:] if row.startswith("Bound 1022 ")
                 and row.split()[2] != lines[sibling].split()[2])
    wrong = lines[sibling].rsplit(" ", 1)[0] + " " + other.split()[-1]
    first_commit = next(i for i, row in enumerate(lines)
                        if row.startswith("Commit 1022 "))
    selected = lines[first_commit].rsplit(" ", 1)[0] + " " + other.split()[2]
    advance = next(i for i, row in enumerate(lines) if row.startswith("Finality 1026 "))
    variants = {
        "missing binding": lines[:bound] + lines[bound + 1:],
        "duplicate binding": lines[:bound] + [lines[bound]] + lines[bound:],
        "reordered TFCs": lines[:tfc] + [lines[tfc + 1], lines[tfc]] + lines[tfc + 2:],
        "sibling certificate substitution": lines[:sibling] + [wrong] + lines[sibling + 1:],
        "wrong selected sibling": lines[:first_commit] + [selected] + lines[first_commit + 1:],
        "missing observed finality lookup": lines[:advance] + lines[advance + 1:],
    }
    for label, changed in variants.items():
        try:
            check_citations("\n".join(changed) + "\n", readout, genesis)
        except ValueError:
            print(label, "rejected", flush=True)
        else:
            raise AssertionError(label + " passed")
