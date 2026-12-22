"""Project the false-XOF standalone v5 gate/word controller."""
from pathlib import Path
import sys

root = Path(sys.argv[1]) / 'engine'
gkr = (root / 'src/gkr.rs').read_text()
cpu = (root / 'upstream/crates/prover/lean_vm_core/src/cpu/mod.rs').read_text()
native = (root.parent / 'native-blake3/src/sumcheck.rs').read_text()
verifier = (root / 'upstream/crates/verifier/src/lib.rs').read_text()


def item(source, head):
    if source.count(head) != 1:
        raise ValueError(f'Missing or ambiguous source item {head!r}')
    start = source.index(head)
    return source[start:source.index('\n}', start) + 2]


def replace(s, start, end, replacement):
    if s.count(start) != 1:
        raise ValueError(f'Ambiguous boundary {start!r}, {end!r}')
    a = s.index(start)
    b = s.index(end, a) + len(end)
    return s[:a] + replacement + s[b:]


# The getter and to_scalar are hand adapters. Require the pinned operations
# and the exact four field types projected into the external definitions.
if native.count("    pub fn claim(&self) -> F {\n        self.claim\n    }") != 1:
    raise ValueError("Reduction::claim changed")
if item(cpu, 'pub fn to_scalar(') != """pub fn to_scalar(value: &F192) -> verifier::E {
    verifier::E::new(value.c0, value.c1, value.c2)
}""":
    raise ValueError("to_scalar changed")
opening = item(verifier, 'pub struct BlakeOpening {')
fields = [x.strip() for x in opening.splitlines()[1:-1] if not x.strip().startswith('///')]
if fields != ['pub point: Vec<E>,', 'pub slices: Vec<E>,', 'pub memory_point: Vec<E>,',
              'pub memory_values: [E; 3],']:
    raise ValueError("Unexpected opening record")

header = """#![allow(dead_code, unused_mut)]
mod ops;
use ops::*;
use ops as verifier;
type F = F192;
"""
scale = item(gkr, 'pub fn verify_scaled(')
controller = item(gkr, 'pub(super) fn verify_outputs(').replace('pub(super) ', '', 1)
if scale.count('verify_outputs(t, r, active, false)?') != 1 or controller.count('if xof {') != 2:
    raise ValueError("Not the standalone flat entry")
# The flat verifier statically selects eq_table_checked. Specialize
# wiring_with to that exact function at the opaque callback boundary.
wired = "wiring_with(r, &gates, &mem, beta, xof, eq_table_checked)"
if (controller.count(wired) != 1 or controller.count('.zip(eq_table_checked(&point))') != 1
        or controller.count('eq_table_checked') != 2 or 'eq_table_serial' in controller):
    raise ValueError("Unexpected equality table selection")
controller = controller.replace(wired, "wiring(r, &gates, &mem, beta, xof)")
controller = replace(controller, 'for word in &mut upper {', '        }\n    }',
                     'unreachable!()\n    }')
controller = replace(controller, 'for (w, v) in xof_weights(beta)', '        }\n    }',
                     'unreachable!()\n    }')
controller = replace(controller, 'let mut check = F::ZERO;', '        check += w * dot;\n    }',
                     'let check = check_linear(&linear, &point, &slices);')
for old, new in [
        ('t.samples(4).into_iter().map(from_scalar).collect()', 'converted(t.samples(4))'),
        ("""t
        .next_scalars(LANES)?
        .into_iter()
        .map(from_scalar)
        .collect()""", 'converted(t.next_scalars(LANES)?)'),
]:
    if controller.count(old) != 1 or new in controller:
        raise ValueError("Unexpected iterator lowering")
    controller = controller.replace(old, new)
conv = item(cpu, 'pub fn from_scalar(')
constants = ''.join(gkr.splitlines(keepends=True)[13:16])
if constants != "const GATE_LOG: usize = 14;\nconst LANES: usize = 64;\nconst WORD_LOG: usize = 8;\n":
    raise ValueError("Unexpected geometry")
Path('src.rs').write_text(header + constants + '\n' + conv + '\n\n' + scale + '\n\n' + controller + '\n')
