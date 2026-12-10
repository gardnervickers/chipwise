//! Tagged binary Serde encoding for the fingerprint stream.

use serde::{Serialize, ser};

use super::{Fingerprint, FingerprintHasher, float_bits};

// Scalars are fixed-width or length-prefixed. Ordered compounds terminate
// explicitly so sequences can be streamed even when Serde omits their length.
#[repr(u8)]
enum Tag {
    Bool,
    Signed,
    Unsigned,
    SignedWide,
    UnsignedWide,
    Float32,
    Float64,
    Char,
    Str,
    Bytes,
    None,
    Some,
    Unit,
    UnitStruct,
    UnitVariant,
    Newtype,
    NewtypeVariant,
    Seq,
    Tuple,
    TupleStruct,
    TupleVariant,
    Struct,
    StructVariant,
    Map,
    Item,
    End,
}

pub(super) struct Encoder<'a> {
    pub(super) hash: &'a mut FingerprintHasher,
}

impl Encoder<'_> {
    fn tag(&mut self, tag: Tag) {
        self.hash.raw([tag as u8]);
    }

    fn scalar(mut self, tag: Tag, bytes: impl AsRef<[u8]>) -> Result<(), Error> {
        self.tag(tag);
        self.hash.raw(bytes);
        Ok(())
    }

    fn named(&mut self, tag: Tag, name: &str) {
        self.tag(tag);
        self.hash.write_str(name);
    }
}

#[derive(Debug)]
pub(super) struct Error;

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("value cannot be encoded for fingerprinting")
    }
}

impl std::error::Error for Error {}

impl ser::Error for Error {
    fn custom<T: std::fmt::Display>(_: T) -> Self {
        Self
    }
}

impl<'a> ser::Serializer for Encoder<'a> {
    type Ok = ();
    type Error = Error;
    type SerializeSeq = Ordered<'a>;
    type SerializeTuple = Ordered<'a>;
    type SerializeTupleStruct = Ordered<'a>;
    type SerializeTupleVariant = Ordered<'a>;
    type SerializeStruct = Ordered<'a>;
    type SerializeStructVariant = Ordered<'a>;
    type SerializeMap = Map<'a>;

    fn serialize_bool(self, value: bool) -> Result<(), Error> {
        self.scalar(Tag::Bool, [u8::from(value)])
    }

    fn serialize_i8(self, value: i8) -> Result<(), Error> {
        self.serialize_i64(value.into())
    }

    fn serialize_i16(self, value: i16) -> Result<(), Error> {
        self.serialize_i64(value.into())
    }

    fn serialize_i32(self, value: i32) -> Result<(), Error> {
        self.serialize_i64(value.into())
    }

    fn serialize_i64(self, value: i64) -> Result<(), Error> {
        self.scalar(Tag::Signed, value.to_le_bytes())
    }

    fn serialize_i128(self, value: i128) -> Result<(), Error> {
        self.scalar(Tag::SignedWide, value.to_le_bytes())
    }

    fn serialize_u8(self, value: u8) -> Result<(), Error> {
        self.serialize_u64(value.into())
    }

    fn serialize_u16(self, value: u16) -> Result<(), Error> {
        self.serialize_u64(value.into())
    }

    fn serialize_u32(self, value: u32) -> Result<(), Error> {
        self.serialize_u64(value.into())
    }

    fn serialize_u64(self, value: u64) -> Result<(), Error> {
        self.scalar(Tag::Unsigned, value.to_le_bytes())
    }

    fn serialize_u128(self, value: u128) -> Result<(), Error> {
        self.scalar(Tag::UnsignedWide, value.to_le_bytes())
    }

    fn serialize_f32(self, value: f32) -> Result<(), Error> {
        if value.is_nan() {
            return Err(Error);
        }
        let bits = if !self.hash.exact_values && value == 0.0 {
            0
        } else {
            value.to_bits()
        };
        self.scalar(Tag::Float32, bits.to_le_bytes())
    }

    fn serialize_f64(self, value: f64) -> Result<(), Error> {
        if value.is_nan() {
            return Err(Error);
        }
        let bits = if self.hash.exact_values {
            value.to_le_bytes()
        } else {
            float_bits(value)
        };
        self.scalar(Tag::Float64, bits)
    }

    fn serialize_char(self, value: char) -> Result<(), Error> {
        self.scalar(Tag::Char, u32::from(value).to_le_bytes())
    }

    fn serialize_str(mut self, value: &str) -> Result<(), Error> {
        self.named(Tag::Str, value);
        Ok(())
    }

    fn serialize_bytes(mut self, value: &[u8]) -> Result<(), Error> {
        self.tag(Tag::Bytes);
        self.hash.write_bytes(value);
        Ok(())
    }

    fn serialize_none(mut self) -> Result<(), Error> {
        self.tag(Tag::None);
        Ok(())
    }

    fn serialize_some<T: Serialize + ?Sized>(mut self, value: &T) -> Result<(), Error> {
        self.tag(Tag::Some);
        value.serialize(self)
    }

    fn serialize_unit(mut self) -> Result<(), Error> {
        self.tag(Tag::Unit);
        Ok(())
    }

    fn serialize_unit_struct(mut self, name: &'static str) -> Result<(), Error> {
        self.named(Tag::UnitStruct, name);
        Ok(())
    }

    fn serialize_unit_variant(
        mut self,
        name: &'static str,
        _index: u32,
        variant: &'static str,
    ) -> Result<(), Error> {
        self.named(Tag::UnitVariant, name);
        self.hash.write_str(variant);
        Ok(())
    }

    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        mut self,
        name: &'static str,
        value: &T,
    ) -> Result<(), Error> {
        self.named(Tag::Newtype, name);
        value.serialize(self)
    }

    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        mut self,
        name: &'static str,
        _index: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<(), Error> {
        self.named(Tag::NewtypeVariant, name);
        self.hash.write_str(variant);
        value.serialize(self)
    }

    fn serialize_seq(mut self, _len: Option<usize>) -> Result<Ordered<'a>, Error> {
        self.tag(Tag::Seq);
        Ok(Ordered(self))
    }

    fn serialize_tuple(mut self, _len: usize) -> Result<Ordered<'a>, Error> {
        self.tag(Tag::Tuple);
        Ok(Ordered(self))
    }

    fn serialize_tuple_struct(
        mut self,
        name: &'static str,
        _: usize,
    ) -> Result<Ordered<'a>, Error> {
        self.named(Tag::TupleStruct, name);
        Ok(Ordered(self))
    }

    fn serialize_tuple_variant(
        mut self,
        name: &'static str,
        _index: u32,
        variant: &'static str,
        _len: usize,
    ) -> Result<Ordered<'a>, Error> {
        self.named(Tag::TupleVariant, name);
        self.hash.write_str(variant);
        Ok(Ordered(self))
    }

    fn serialize_struct(mut self, name: &'static str, _: usize) -> Result<Ordered<'a>, Error> {
        self.named(Tag::Struct, name);
        Ok(Ordered(self))
    }

    fn serialize_struct_variant(
        mut self,
        name: &'static str,
        _index: u32,
        variant: &'static str,
        _len: usize,
    ) -> Result<Ordered<'a>, Error> {
        self.named(Tag::StructVariant, name);
        self.hash.write_str(variant);
        Ok(Ordered(self))
    }

    fn serialize_map(mut self, _len: Option<usize>) -> Result<Map<'a>, Error> {
        self.tag(Tag::Map);
        Ok(Map {
            encoder: self,
            entries: Vec::new(),
            pending: None,
        })
    }
}

pub(super) struct Ordered<'a>(Encoder<'a>);

impl Ordered<'_> {
    fn item<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        self.0.tag(Tag::Item);
        value.serialize(Encoder { hash: self.0.hash })
    }

    fn field<T: Serialize + ?Sized>(&mut self, key: &str, value: &T) -> Result<(), Error> {
        self.0.tag(Tag::Item);
        self.0.hash.write_str(key);
        value.serialize(Encoder { hash: self.0.hash })
    }
}

macro_rules! ordered {
    ($trait:ident, $method:ident $(, $key:ident)?) => {
        impl ser::$trait for Ordered<'_> {
            type Ok = ();
            type Error = Error;

            fn $method<T: Serialize + ?Sized>(
                &mut self,
                $($key: &'static str,)?
                value: &T,
            ) -> Result<(), Error> {
                ordered!(@append self, value $(, $key)?)
            }

            fn end(mut self) -> Result<(), Error> {
                self.0.tag(Tag::End);
                Ok(())
            }
        }
    };
    (@append $self:ident, $value:ident) => { $self.item($value) };
    (@append $self:ident, $value:ident, $key:ident) => { $self.field($key, $value) };
}

ordered!(SerializeSeq, serialize_element);
ordered!(SerializeTuple, serialize_element);
ordered!(SerializeTupleStruct, serialize_field);
ordered!(SerializeTupleVariant, serialize_field);
ordered!(SerializeStruct, serialize_field, key);
ordered!(SerializeStructVariant, serialize_field, key);

pub(super) struct Map<'a> {
    encoder: Encoder<'a>,
    entries: Vec<Fingerprint>,
    pending: Option<FingerprintHasher>,
}

impl ser::SerializeMap for Map<'_> {
    type Ok = ();
    type Error = Error;

    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<(), Error> {
        if self.pending.is_some() {
            return Err(Error);
        }
        let mut entry = FingerprintHasher {
            exact_values: self.encoder.hash.exact_values,
            ..Default::default()
        };
        key.serialize(Encoder { hash: &mut entry })?;
        self.pending = Some(entry);
        Ok(())
    }

    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        let mut entry = self.pending.take().ok_or(Error)?;
        value.serialize(Encoder { hash: &mut entry })?;
        self.entries.push(entry.finish().ok_or(Error)?);
        Ok(())
    }

    fn end(mut self) -> Result<(), Error> {
        if self.pending.is_some() {
            return Err(Error);
        }
        // Canonicalize unordered iteration while keeping each key paired
        // with its value. Only maps allocate temporary storage.
        if !self.encoder.hash.exact_values {
            self.entries.sort_unstable();
        }
        self.encoder.hash.write_u64(self.entries.len() as u64);
        for entry in self.entries {
            self.encoder.hash.raw(entry.as_bytes());
        }
        Ok(())
    }
}
