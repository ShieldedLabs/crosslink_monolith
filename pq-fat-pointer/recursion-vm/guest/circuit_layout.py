# A whole certificate as one circuit of compressions. Row `local + 1024 * seat` holds
# compression `local` of a seat: 561 of its signature, then the two of its roster row,
# then the one of roster tree node `seat`. The rows are the prover's. A sumcheck holds
# their cells to the public ones and to each other, and this is its verifier, which never
# reads a row.
#
# Cells of a row: 0 and 1 the key, 2 to 5 the message, 6 the counter with the length and
# flags, 7 and 8 the output.
SEAT_CELLS = 12  # selected, stake, key (3), finalizer (2), digest (2), the nodes three WOTS layers sign (3)
SEAT_DIGEST = 7
SEAT_NODES = 9

ROW_FORS = 4
ROW_QUADS = 196
LAYER_AT = [201, 319, 437]
LAYER_HEIGHT = [8, 8, 14]
LAYER_BIT = [0, 8, 16]
ROW_HEAD = 561
ROW_LAST = 562
ROW_NODE = 563

# The challenges and the sent cells of the wiring sumcheck.
W_ROW = 0
W_COL = 24
W_END = 40
W_CELL = 64
W_CLAIM = 80
W_PRODUCT = 81
W_LEN = 82

# Tables over the rows of one signature. The first six are read through one pointer to the
# current chain row.
T_STEP = 0
T_EQ = 576
T_SUM = 1152
T_S1 = 1728
T_S2 = 2304
T_S3 = 2880
T_SLOT = 3456
T_FROM = 3648
T_NA = 3840
T_NV = 4672
T_RAW = 5504
T_CONST = 5520
T_LEN = 5560

K_PRODUCT = 0
K_COUNTER = 1
K_A = 2
K_V = 3
K_KEY0 = 4
K_KEY1 = 5
K_WHO0 = 6
K_WHO1 = 7
K_DIGEST0 = 8
K_DIGEST1 = 9
K_NODE0 = 10
K_NODE1 = 11
K_NODE2 = 12
K_TOP = 13
K_VOTE = 14
K_SEAT_A = 15
K_SEAT_V = 16
K_HEAD = 17
K_LAST0 = 21
K_LAST1 = 22
K_LEAF = 23
K_INNER = 24
K_NODE_A = 25
K_LEFT = 26
K_RIGHT = 27
K_NODE_V = 28
