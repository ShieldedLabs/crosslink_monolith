//! Serialization and deserialization for Zcash blocks.

use std::{borrow::Borrow, io, sync::Arc};

use byteorder::{LittleEndian, ReadBytesExt, WriteBytesExt};
use chrono::{TimeZone, Utc};
use hex::{FromHex, FromHexError};

use crate::{
    block::{header::ZCASH_BLOCK_VERSION, merkle, Block, CountedHeader, Hash, Header, Height},
    parameters::{Network, NetworkUpgrade},
    serialization::{
        CompactSizeMessage, ReadZcashExt, SerializationError, ZcashDeserialize,
        ZcashDeserializeInto, ZcashSerialize,
    },
    work::{difficulty::CompactDifficulty, equihash},
};

use zcash_primitives::bft;

/// The maximum size of a Zcash block, in bytes: the bound parsing, network messages and
/// preallocation take. Whether a block at a given height may be this large is
/// [`max_block_bytes_at`].
///
/// Post-Sapling, this is also the maximum size of a transaction
/// in the Zcash specification. (But since blocks also contain a
/// block header and transaction count, the maximum size of a
/// transaction in the chain is approximately 1.5 kB smaller.)
pub const MAX_BLOCK_BYTES: u64 = 2_000_000;

/// The block size limit before FeaturenetUpgrade3. The featurenet cut it from
/// [`MAX_BLOCK_BYTES`] while the new network could not stream blocks; it carries each block in
/// one message since STP 1.0 (up to 4 MiB), so FeaturenetUpgrade3 restores the Zcash limit (#168).
pub const FEATURENET_SMALL_BLOCK_BYTES: u64 = 100_000;

/// The most a block at `height` may be, serialized: [`FEATURENET_SMALL_BLOCK_BYTES`] before
/// FeaturenetUpgrade3, and [`MAX_BLOCK_BYTES`] from it.
pub fn max_block_bytes_at(network: &Network, height: Height) -> u64 {
    let restored = NetworkUpgrade::FeaturenetUpgrade3
        .activation_height(network)
        .is_some_and(|activation_height| height >= activation_height);
    if restored {
        MAX_BLOCK_BYTES
    } else {
        FEATURENET_SMALL_BLOCK_BYTES
    }
}

/// Checks if a block header version is valid.
///
/// Zebra could encounter a [`Header`] with an invalid version when serializing a block header constructed
/// in memory with the wrong version in tests or the getblocktemplate RPC.
///
/// The getblocktemplate RPC generates a template with version 4. The miner generates the actual block,
/// and then we deserialize it and do this check.
///
/// All other blocks are deserialized when we receive them, and never modified,
/// so the deserialisation would pick up any errors.
fn check_version(version: u32) -> Result<(), &'static str> {
    match version {
        // The Zcash specification says that:
        // "The current and only defined block version number for Zcash is 4."
        // but this is not actually part of the consensus rules, and in fact
        // broken mining software created blocks that do not have version 4.
        // There are approximately 4,000 blocks with version 536870912; this
        // is the bit-reversal of the value 4, indicating that mining pool
        // reversed bit-ordering of the version field. Because the version field
        // was not properly validated, these blocks were added to the chain.
        //
        // The only possible way to work around this is to do a similar hack
        // as the overwintered field in transaction parsing, which we do here:
        // treat the high bit (which zcashd interprets as a sign bit) as an
        // indicator that the version field is meaningful.
        version if version >> 31 != 0 => Err("high bit was set in version field"),

        // # Consensus
        //
        // > The block version number MUST be greater than or equal to 4.
        //
        // https://zips.z.cash/protocol/protocol.pdf#blockheader
        version if version < ZCASH_BLOCK_VERSION => Err("version must be at least 4"),

        _ => Ok(()),
    }
}

impl Header {
    /// Writes every field of the header but the fat pointer: the version through the Equihash
    /// solution, the bytes a standard Equihash miner hashes.
    #[allow(clippy::unwrap_in_result)]
    pub fn zcash_serialize_without_fat_pointer<W: io::Write>(
        &self,
        mut writer: W,
    ) -> Result<(), io::Error> {
        check_version(self.version).map_err(io::Error::other)?;

        writer.write_u32::<LittleEndian>(self.version)?;
        self.previous_block_hash.zcash_serialize(&mut writer)?;
        writer.write_all(&self.merkle_root.0[..])?;
        writer.write_all(&self.commitment_bytes[..])?;
        writer.write_u32::<LittleEndian>(
            self.time
                .timestamp()
                .try_into()
                .expect("deserialized and generated timestamps are u32 values"),
        )?;
        writer.write_u32::<LittleEndian>(self.difficulty_threshold.0)?;
        writer.write_all(&self.nonce[..])?;
        self.solution.zcash_serialize(&mut writer)?;
        Ok(())
    }

    /// Writes the header, then from version 5 its block's certificate section: the fat
    /// pointer's signatures, which a block carries between its header and its transactions.
    /// These are the bytes a block starts with, and what the state stores for a header.
    pub fn zcash_serialize_with_certificate<W: io::Write>(&self, mut writer: W) -> Result<(), io::Error> {
        self.zcash_serialize(&mut writer)?;
        if self.logical_version() >= 5 {
            self.fat_pointer_to_tfc.write_certificate(&mut writer)?;
        }
        Ok(())
    }

    /// Reads what [`Header::zcash_serialize_with_certificate`] wrote, the signatures into the
    /// header's fat pointer.
    pub fn zcash_deserialize_with_certificate<R: io::Read>(mut reader: R) -> Result<Self, SerializationError> {
        let mut header = Header::zcash_deserialize(&mut reader)?;
        if header.logical_version() >= 5 {
            header.fat_pointer_to_tfc.signatures = bft::FatPointerToTFC::read_certificate(&mut reader)?;
        }
        Ok(header)
    }
}

impl ZcashSerialize for Header {
    /// From version 5 a header carries its fat pointer's `bft_info` (the TFC hash, height and
    /// round) but not its signatures, which are its block's certificate section.
    fn zcash_serialize<W: io::Write>(&self, mut writer: W) -> Result<(), io::Error> {
        self.zcash_serialize_without_fat_pointer(&mut writer)?;

        if self.logical_version() >= 5 {
            writer.write_all(&self.fat_pointer_to_tfc.vote_for_block_without_finalizer_public_key)?;
        }
        // if logical_version >= 6 {
        //     writer.write_all(&self.temp_command_buf.data)?;
        // }
        Ok(())
    }
}

impl ZcashDeserialize for Header {
    /// A header read alone has a fat pointer with no signatures; see [`Header::zcash_serialize`].
    fn zcash_deserialize<R: io::Read>(mut reader: R) -> Result<Self, SerializationError> {
        let version = reader.read_u32::<LittleEndian>()?;
        check_version(version).map_err(SerializationError::Parse)?;

        let logical_version = if version & 0xffff_0000 != 0 {
            version.reverse_bits()
        } else {
            version
        };

        Ok(Header {
            version,
            previous_block_hash: Hash::zcash_deserialize(&mut reader)?,
            merkle_root: merkle::Root(reader.read_32_bytes()?),
            commitment_bytes: reader.read_32_bytes()?.into(),
            // This can't panic, because all u32 values are valid `Utc.timestamp`s
            time: Utc
                .timestamp_opt(reader.read_u32::<LittleEndian>()?.into(), 0)
                .single()
                .ok_or(SerializationError::Parse(
                    "out-of-range number of seconds and/or invalid nanosecond",
                ))?,
            difficulty_threshold: CompactDifficulty(reader.read_u32::<LittleEndian>()?),
            nonce: reader.read_32_bytes()?.into(),
            solution: equihash::Solution::zcash_deserialize(&mut reader)?,
            fat_pointer_to_tfc: {
                let mut fat_pointer = bft::FatPointerToTFC::null();
                if logical_version >= 5 {
                    reader.read_exact(&mut fat_pointer.vote_for_block_without_finalizer_public_key)?;
                }
                fat_pointer
            },
            // temp_command_buf: {
            //     let mut buf = crate::block::CommandBuf::empty();
            //     if logical_version >= 6 {
            //         reader.read_exact(&mut buf.data)?
            //     }
            //     buf
            // },
        })
    }
}

impl ZcashSerialize for CountedHeader {
    #[allow(clippy::unwrap_in_result)]
    fn zcash_serialize<W: io::Write>(&self, mut writer: W) -> Result<(), io::Error> {
        self.header.zcash_serialize(&mut writer)?;

        // A header-only message has zero transactions in it.
        let transaction_count =
            CompactSizeMessage::try_from(0).expect("0 is below the message size limit");
        transaction_count.zcash_serialize(&mut writer)?;

        Ok(())
    }
}

impl ZcashDeserialize for CountedHeader {
    fn zcash_deserialize<R: io::Read>(mut reader: R) -> Result<Self, SerializationError> {
        let header = CountedHeader {
            header: (&mut reader).zcash_deserialize_into()?,
        };

        // We ignore the number of transactions in a header-only message,
        // it should always be zero.
        let _transaction_count: CompactSizeMessage = (&mut reader).zcash_deserialize_into()?;

        Ok(header)
    }
}

impl ZcashSerialize for Block {
    fn zcash_serialize<W: io::Write>(&self, mut writer: W) -> Result<(), io::Error> {
        // All block structs are validated when they are parsed.
        // So we don't need to check MAX_BLOCK_BYTES here, until
        // we start generating our own blocks (see #483).
        //
        // The certificate section sits between the header and the transactions.
        self.header.zcash_serialize_with_certificate(&mut writer)?;
        self.transactions.zcash_serialize(&mut writer)?;
        Ok(())
    }
}

impl ZcashDeserialize for Block {
    fn zcash_deserialize<R: io::Read>(reader: R) -> Result<Self, SerializationError> {
        // # Consensus
        //
        // > The size of a block MUST be less than or equal to 2000000 bytes.
        //
        // https://zips.z.cash/protocol/protocol.pdf#blockheader
        //
        // If the limit is reached, we'll get an UnexpectedEof error
        let limited_reader = &mut reader.take(MAX_BLOCK_BYTES);
        Ok(Block {
            header: Arc::new(Header::zcash_deserialize_with_certificate(&mut *limited_reader)?),
            transactions: limited_reader.zcash_deserialize_into()?,
        })
    }
}

/// A serialized block.
///
/// Stores bytes that are guaranteed to be deserializable into a [`Block`].
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct SerializedBlock {
    bytes: Vec<u8>,
}

/// Build a [`SerializedBlock`] by serializing a block.
impl<B: Borrow<Block>> From<B> for SerializedBlock {
    fn from(block: B) -> Self {
        SerializedBlock {
            bytes: block
                .borrow()
                .zcash_serialize_to_vec()
                .expect("Writing to a `Vec` should never fail"),
        }
    }
}

/// Access the serialized bytes of a [`SerializedBlock`].
impl AsRef<[u8]> for SerializedBlock {
    fn as_ref(&self) -> &[u8] {
        self.bytes.as_ref()
    }
}

impl From<Vec<u8>> for SerializedBlock {
    fn from(bytes: Vec<u8>) -> Self {
        Self { bytes }
    }
}

impl FromHex for SerializedBlock {
    type Error = FromHexError;

    fn from_hex<T: AsRef<[u8]>>(hex: T) -> Result<Self, Self::Error> {
        let bytes = Vec::from_hex(hex)?;
        Ok(SerializedBlock { bytes })
    }
}
