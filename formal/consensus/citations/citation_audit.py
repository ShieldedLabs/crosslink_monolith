"""Compare the sibling-and-restart citation probes with audited harness effects."""

from citations.history_audit import actual_tip, expected_rows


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
        if [row[1:5] for row in rows if row[0] == "Commit"] != commits:
            raise ValueError("published citations differ from accepted blocks")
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
    variants = {
        "missing binding": lines[:bound] + lines[bound + 1:],
        "duplicate binding": lines[:bound] + [lines[bound]] + lines[bound:],
        "reordered TFCs": lines[:tfc] + [lines[tfc + 1], lines[tfc]] + lines[tfc + 2:],
        "sibling certificate substitution": lines[:sibling] + [wrong] + lines[sibling + 1:],
    }
    for label, changed in variants.items():
        try:
            check_citations("\n".join(changed) + "\n", readout, genesis)
        except ValueError:
            print(label, "rejected", flush=True)
        else:
            raise AssertionError(label + " passed")
