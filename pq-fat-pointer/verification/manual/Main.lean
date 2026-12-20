import VersoManual
import Manual

open Verso.Genre.Manual

/-- Standalone HTML. The declaration browser supplies full-text search.
    Every manual page can be read without a third-party script service. -/
def settings : RenderConfig := {
  features := {}
  rootTocDepth := some 1
  sourceLink := some "https://github.com/ShieldedLabs/crosslink_monolith/tree/formal/blincs-flat/pq-fat-pointer/verification"
  issueLink := some "https://github.com/ShieldedLabs/crosslink_monolith/issues"
}

def main (options : List String) : IO UInt32 :=
  manualMain (%doc Manual) (options := options) (config := settings)
