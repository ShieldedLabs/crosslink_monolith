# Writing the ZIPs

The [ZIPs](../zips.md) are Crosslink's specification, written as drafts for the
[zcash/zips](https://github.com/zcash/zips) repository. Each covers one part of the
protocol. Together they are the design; the rest of this book explains and analyses it.

## What a ZIP holds

A ZIP specifies what every implementation must do to agree with the others: consensus rules,
encodings, parameters, and the network, RPC and light-client protocols that other software
relies on. It says enough for a second, independent implementation, and nothing about how
Zebra Crosslink is built: storage, threads, caching and module layout stay out. Zebra
Crosslink appears only in `TODO` lines. Reference implementation holds one for each thing it
does not yet do as specified.

## Form

Each file is named as its draft would be in zcash/zips, `draft-shieldedlabs-crosslink-<part>.md`,
and follows [ZIP 0](https://zips.z.cash/zip-0000) and that repository's
[Markdown template](https://github.com/zcash/zips/blob/main/zips/zip-template.md), so that a
copy for zcash/zips needs only the two edits noted below.

- The file opens with the notice that it is an unofficial, automatically maintained draft.
  Keep it word for word, and give a new ZIP the same one. A copy for zcash/zips drops it.
- The preamble follows, indented four spaces: `ZIP: Unassigned`, `Title`, `Owners`,
  `Status: Draft`, `Category`, `Created`, `License: MIT`, then `Discussions-To` and
  `Pull-Request` once they exist.
- The top-level sections are `#` headings in this order: Terminology, Abstract, Motivation,
  Privacy Implications, Requirements, Non-requirements, Specification, Rationale, Deployment,
  Reference implementation, Open issues, References, written as here. Parts of a section use
  `##` and below.
- Citations are footnotes, `[^zip-0200]`, defined under References. Cite a ZIP or the Zcash
  Protocol Specification by its absolute URL, `https://zips.z.cash/zip-0200` or
  `https://zips.z.cash/protocol/protocol.pdf#networks`; a copy for zcash/zips drops the
  `https://zips.z.cash/` prefix. Link another Crosslink ZIP by its file name, which works in
  both places.
- A ZIP links to nothing else in this book. Other pages link into the ZIPs instead: a page
  that explains a rule links to the ZIP section that specifies it.
- Link a term's first use in a section to the section that defines it.
- Math is KaTeX between `$` signs, without this book's `macros.txt`, which zcash/zips lacks.

## Language

- Only Specification and Deployment are normative. There "MUST", "MUST NOT", "SHOULD",
  "SHOULD NOT" and "MAY" in capitals carry their [BCP 14](https://www.rfc-editor.org/info/bcp14)
  meanings; no other section uses them in capitals.
- Motivation says why the change is wanted; Requirements say what the Specification must
  achieve; Rationale says why this design was chosen over the alternatives. None of them
  specifies anything.
- A constant is named once, as $\mathsf{NAME}$ with its value per network, and used by name.
- A security or privacy argument sits next to the rule it supports. Privacy consequences are
  also listed under Privacy Implications.
- Write the protocol as it is, in the present tense: no dates, release numbers or design
  versions; no "now", "currently", "no longer" or "new"; no comparison with an earlier design,
  and no "X, not Y" where Y is one; no provenance for a rule; no warning or denial that answers
  a question instead of specifying. Rationale names an alternative only where a reader would
  otherwise propose it, never a design Crosslink once had. History lives in git.
- Outside `TODO` lines, a ZIP never cites the code. If it needs the code to be understood, the
  ZIP has failed.
- One precise sentence beats three cautious ones.

## Terms

The [Glossary](../glossary.md) is the one list of Crosslink's terms. Each entry gives the
term, its meaning in a line, the ZIP section that defines it, and the code's name for it where
that differs. That entry is the only place a code name appears; all prose uses the term.

A ZIP's Terminology section defines the terms the ZIP introduces and cites the ZIP that
defines each other term it relies on. A term is defined once. A new term gets a glossary entry
in the same change, and a renamed term is renamed throughout the book.

## Stubs and upkeep

A line starting `TODO` stands for text not yet written. It may name sources anywhere: book
pages, other documents, and code, by paths in the crosslink_monolith repository. Whoever
writes that part of the design replaces it in one pass, from those sources checked against
the code; nobody else fills it. The first write-up may keep its sources' wording; later edits
bring it into ZIP form a paragraph at a time.

The text between the `TODO` lines is a rough first draft, written quickly by AI agents from the
TFL Book, this book and the code, and not yet reviewed by the designers of each part. None of it
is settled. Whoever writes a part properly may replace its text wholesale rather than a
paragraph at a time.

When code changes the protocol, the same commit fixes the ZIP text the change makes false.
The edit replaces what became false rather than adding to it, and leaves the section no longer
than it needs to be. It brings each paragraph it touches into the form above, and leaves
the paragraphs it doesn't touch alone, so every edit leaves the ZIPs a little closer to
finished.
