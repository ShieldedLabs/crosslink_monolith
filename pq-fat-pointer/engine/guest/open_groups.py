# A level-zero group reads the same folding coefficients once. Each
# query keeps its own slot, leaf, fold and Merkle path. Separate path
# frames keep their dispatch tables out of the unrolled row arithmetic.
def flat_walk(cap, flags, query, link, tie, tabs, d0, d1, path_depth: Const):
    walk = walk_run(path_depth)
    walk[0] = d0
    walk[1] = d1
    run = addr(walk)
    link[GEN] = run
    walk_path(walk, run, query[GEN ** Q_WINS], query[GEN ** Q_FOLD], link[1], tie, tabs, cap, flags, path_depth)
    return

def flat_open_rows(cap, flags, eqw, queries, tabs, links, n_last, groups, start: Const, count: Const, folds: Const, path_depth: Const, z: Const):
    for x in mul_range(1, groups):
        group = links * x ** count
        for i in unroll(0, count):
            interleave = const(2 ** folds)
            # Each mark is a distinct power of GEN, including the tail.
            query, tie = open_query(queries, n_last, x ** count * GEN ** (start + i))
            row = StackBuf(LANES_0)
            digest = StackBuf(2)
            level0_leaf(row, digest, interleave, z)
            query[GEN ** Q_FOLD] = level0_fold(row, eqw, interleave, z)
            flat_walk(cap, flags, query, group * GEN ** i, tie, tabs, digest[0], digest[1], path_depth)
    return

def flat_open(cap, flags, eqw, queries, tabs, n: Const, folds: Const, path_depth: Const, z: Const):
    # Fourteen divides common top-level query counts (56, 112 and 224).
    # Keep a single-row tail for all other shapes. The same links array
    # spans the two loops, so the first tail path still has a predecessor.
    stride = 14
    prefix = stride * (n // stride)
    links = HeapBuf(GEN ** (n + 1))
    links[1] = 0
    flat_open_rows(cap, flags, eqw, queries, tabs, links, GEN ** (n - 1), GEN ** (n // stride), 0, stride, folds, path_depth, z)
    if const(n % stride != 0):
        flat_open_rows(cap, flags, eqw, queries, tabs, links * GEN ** prefix, GEN ** (n - 1), GEN ** (n % stride), prefix, 1, folds, path_depth, z)
    return
