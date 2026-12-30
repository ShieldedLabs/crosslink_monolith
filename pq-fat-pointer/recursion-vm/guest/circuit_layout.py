# A whole certificate as one circuit of compressions. Row `local + 512 * seat` holds
# compression `local` of a seat: 405 of its signature, the one that ties the vote to the
# finalizer's name, the one of its roster row, then the one of roster tree node `seat`. A
# lone seat has 512 more rows, which are free. The rows are the prover's. A sumcheck holds
# their cells to the public ones and to each other, and this is its verifier, which never
# reads a row.
#
# Cells of a row: 0 and 1 the key, 2 to 5 the message, 6 the counter with the length and
# flags, 7 and 8 the output.
#
# A seat's cells: selected, stake, the key's hash (2), finalizer (2), digest (2), the nodes
# both WOTS layers sign (2), P (2), root. The second of the key's hash has the last 8 of the
# key's 24 bytes in its low half, and the prover's own above.
SEAT_CELLS = 13
SEAT_DIGEST = 6
SEAT_NODES = 8
SEAT_P = 10

ROW_FORS = 3
ROW_FOLDS = 146
LAYER_AT = [150, 274]
LAYER_HEIGHT = [14, 20]
LAYER_BIT = [0, 14]
ROW_KEY = 404
ROW_NAME = 405
ROW_LEAF = 406
ROW_NODE = 407

# The version, both heights and the layer count of a signature.
SHAPE = 134222905
# "BLINCS-VK-v1", and the frame of the context "crosslink vote".
KEY_TAG = 15307632624167680282135710786
VOTE_TAG = 134856594716289121968820712467861802496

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
T_EQ = 416
T_SUM = 832
T_S1 = 1248
T_S2 = 1664
T_S3 = 2080
T_SLOT = 2496
T_FROM = 2624
T_NA = 2752
T_NV = 3424
T_RAW = 4096
T_CONST = 4112
T_LEN = 4153

K_PRODUCT = 0
K_COUNTER = 1
K_A = 2
K_V = 3
K_KEY0 = 4
K_KEY1 = 5
K_ID0 = 6
K_ID1 = 7
K_TAIL = 8
K_NAME0 = 9
K_NAME1 = 10
K_DIGEST0 = 11
K_DIGEST1 = 12
K_NODE0 = 13
K_NODE1 = 14
K_TOP = 15
K_FIXED = 16
K_WORD = 17
K_SEAT_A = 29
K_SEAT_V = 30
K_HEAD = 31
K_LEAF = 35
K_INNER = 36
K_NODE_A = 37
K_LEFT = 38
K_RIGHT = 39
K_NODE_V = 40
