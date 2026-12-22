module

import ApplicationHash
import Blake3Chunk
meta import ApplicationHash
meta import Blake3Chunk

/-!
Executable checks from the [official BLAKE3 vectors](https://github.com/BLAKE3-team/BLAKE3/blob/3d2992d47ca48a023da9f20dd458d1dadc3ab895/test_vectors/test_vectors.json)
released under [CC0 1.0](https://github.com/BLAKE3-team/BLAKE3/blob/3d2992d47ca48a023da9f20dd458d1dadc3ab895/LICENSE_CC0).
All 17 cases through 1024 bytes use the first 32 bytes of keyed_hash and
derive_key. The 11 cases through 64 bytes also use keyed_hash bytes 64–95.
Run both implementations and require each to match the published bytes.
The negative examples below check the direct specification's domain guard.
These are runtime checks, separate from the theorems in Blake3Agreement.
-/

namespace ApplicationHashVectors
open ApplicationHash

private def key := "whats the Elvish word for friend".toUTF8.toList
private def context := "BLAKE3 2019-12-27 16:29:52 test vectors context".toUTF8.toList

private def input (n : Nat) : List UInt8 :=
  (List.range n).map fun i => UInt8.ofNat (i % 251)

private def hex (bs : List UInt8) : String :=
  String.ofList (bs.flatMap fun b => [Nat.digitChar (b.toNat / 16), Nat.digitChar (b.toNat % 16)])

private def pair (n : Nat) (k d : String) : Bool :=
  let data := input n
  hex (keyed key data) == k && hex (derive context data) == d &&
    (Blake3Chunk.keyed key data).map hex == some k &&
    (Blake3Chunk.derive context data).map hex == some d

#guard pair 0
  "92b2b75604ed3c761f9d6f62392c8a9227ad0ea3f09573e783f1498a4ed60d26"
  "2cc39783c223154fea8dfb7c1b1660f2ac2dcbd1c1de8277b0b0dd39b7e50d7d"
#guard pair 1
  "6d7878dfff2f485635d39013278ae14f1454b8c0a3a2d34bc1ab38228a80c95b"
  "b3e2e340a117a499c6cf2398a19ee0d29cca2bb7404c73063382693bf66cb06c"
#guard pair 2
  "5392ddae0e0a69d5f40160462cbd9bd889375082ff224ac9c758802b7a6fd20a"
  "1f166565a7df0098ee65922d7fea425fb18b9943f19d6161e2d17939356168e6"
#guard pair 3
  "39e67b76b5a007d4921969779fe666da67b5213b096084ab674742f0d5ec62b9"
  "440aba35cb006b61fc17c0529255de438efc06a8c9ebf3f2ddac3b5a86705797"
#guard pair 4
  "7671dde590c95d5ac9616651ff5aa0a27bee5913a348e053b8aa9108917fe070"
  "f46085c8190d69022369ce1a18880e9b369c135eb93f3c63550d3e7630e91060"
#guard pair 5
  "73ac69eecf286894d8102018a6fc729f4b1f4247d3703f69bdc6a5fe3e0c8461"
  "1f24eda69dbcb752847ec3ebb5dd42836d86e58500c7c98d906ecd82ed9ae47f"
#guard pair 6
  "82d3199d0013035682cc7f2a399d4c212544376a839aa863a0f4c91220ca7a6d"
  "be96b30b37919fe4379dfbe752ae77b4f7e2ab92f7ff27435f76f2f065f6a5f4"
#guard pair 7
  "af0a7ec382aedc0cfd626e49e7628bc7a353a4cb108855541a5651bf64fbb28a"
  "dc3b6485f9d94935329442916b0d059685ba815a1fa2a14107217453a7fc9f0e"
#guard pair 8
  "be2f5495c61cba1bb348a34948c004045e3bd4dae8f0fe82bf44d0da245a0600"
  "2b166978cef14d9d438046c720519d8b1cad707e199746f1562d0c87fbd32940"
#guard pair 63
  "bb1eb5d4afa793c1ebdd9fb08def6c36d10096986ae0cfe148cd101170ce37ae"
  "b6451e30b953c206e34644c6803724e9d2725e0893039cfc49584f991f451af3"
#guard pair 64
  "ba8ced36f327700d213f120b1a207a3b8c04330528586f414d09f2f7d9ccb7e6"
  "a5c4a7053fa86b64746d4bb688d06ad1f02a18fce9afd3e818fefaa7126bf73e"
#guard pair 65
  "c0a4edefa2d2accb9277c371ac12fcdbb52988a86edc54f0716e1591b4326e72"
  "51fd05c3c1cfbc8ed67d139ad76f5cf8236cd2acd26627a30c104dfd9d3ff8a8"
#guard pair 127
  "c64200ae7dfaf35577ac5a9521c47863fb71514a3bcad18819218b818de85818"
  "c91c090ceee3a3ac81902da31838012625bbcd73fcb92e7d7e56f78deba4f0c3"
#guard pair 128
  "b04fe15577457267ff3b6f3c947d93be581e7e3a4b018679125eaf86f6a628ec"
  "81720f34452f58a0120a58b6b4608384b5c51d11f39ce97161a0c0e442ca0225"
#guard pair 129
  "d4a64dae6cdccbac1e5287f54f17c5f985105457c1a2ec1878ebd4b57e20d38f"
  "938d2d4435be30eafdbb2b7031f7857c98b04881227391dc40db3c7b21f41fc1"
#guard pair 1023
  "c951ecdf03288d0fcc96ee3413563d8a6d3589547f2c2fb36d9786470f1b9d6e"
  "74a16c1c3d44368a86e1ca6df64be6a2f64cce8f09220787450722d85725dea5"
#guard pair 1024
  "75c46f6f3d9eb4f55ecaaee480db732e6c2105546f1e675003687c31719c7ba4"
  "7356cd7720d5b66b6d0697eb3177d9f8d73a4a5c5e968896eb6a689684302706"

private def second (n : Nat) (expected : String) : Bool :=
  let data := input n
  hex (xof key data 1) == expected && (Blake3Chunk.keyed key data 1).map hex == some expected

#guard second 0 "3b73cbf97b797d5e59948c7ef788f54372df45e45e4293c7dc18c1d41144a975"
#guard second 1 "4e0cf7074885e92b0e3f125978b4154986d4fb202a3f331a3fb6cf349a3a70e4"
#guard second 2 "5f658be144bab0f6f16500dee4aa5967fc2c586d85a04caddec90fffb7633f46"
#guard second 3 "bab1a9c0f01def762a77e2e8545d4dec241e98a89b6db2e9a5b070fc110caae2"
#guard second 4 "1ecf81105f798d76a10ae413f3d925787d6216a7eb444e510fd56916f1d753a5"
#guard second 5 "cc6b38fa6024886f2c078bfe09b5d9e6584cd6c521c3bb52f4de7687b37117a2"
#guard second 6 "00842a5383c4d907c932f34490aaf00064de8cdb157357bde37c1504d2960034"
#guard second 7 "5d5fd6406c437b79bcaad6c7bdf1cf4bd56a893c3eb9510335a7a798548c6753"
#guard second 8 "340d13dd09b255ccd5112a94238f2be3c0b5b7ecde06580426a93e0708555a26"
#guard second 63 "47abb38291058c97474ef6ddd190d30fc318185c09ca1589d2024f0a6f16d45f"
#guard second 64 "93f77a21b17a152ebaca1695733fdb086e23cd0eb48c41c034d52523fc21236e"

#guard (Blake3Chunk.keyed (input 31) []).isNone
#guard (Blake3Chunk.keyed (input 33) []).isNone
#guard (Blake3Chunk.keyed key (input 1025)).isNone
#guard (Blake3Chunk.keyed key [] (2^58)).isNone
#guard (Blake3Chunk.keyed key [] (2^58 - 1)).isSome
#guard (Blake3Chunk.derive (input 1025) []).isNone
#guard (Blake3Chunk.derive [] (input 1025)).isNone
#guard (Blake3Chunk.derive (input 1024) (input 1024)).isSome

end ApplicationHashVectors
