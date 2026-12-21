//! Types that read broker responses leniently.
//!
//! Broker responses are not trusted. So that a field of an unexpected type does not fail the
//! whole parse, these types accept any value and leave it to the user of the value to decide
//! whether its shape is usable. Strings are borrowed from the body where possible, so there
//! is no allocation per field.

use std::borrow::Cow;
use std::fmt;
use std::marker::PhantomData;

use serde::de::value::MapAccessDeserializer;
use serde::de::{Deserialize, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};

/// A field that keeps its value if it is a string, and otherwise only the fact that it was
/// not a string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Text<'a>(Option<Cow<'a, str>>);

impl Text<'_> {
    /// The value, if it was a string.
    pub(crate) fn as_str(&self) -> Option<&str> {
        self.0.as_deref()
    }
}

impl<'de: 'a, 'a> Deserialize<'de> for Text<'a> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(TextVisitor(PhantomData))
    }
}

struct TextVisitor<'a>(PhantomData<&'a ()>);

impl<'de: 'a, 'a> Visitor<'de> for TextVisitor<'a> {
    type Value = Text<'a>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any JSON value")
    }

    fn visit_borrowed_str<E>(self, value: &'de str) -> Result<Text<'a>, E> {
        Ok(Text(Some(Cow::Borrowed(value))))
    }

    fn visit_str<E>(self, value: &str) -> Result<Text<'a>, E> {
        Ok(Text(Some(Cow::Owned(value.to_owned()))))
    }

    fn visit_string<E>(self, value: String) -> Result<Text<'a>, E> {
        Ok(Text(Some(Cow::Owned(value))))
    }

    fn visit_bool<E>(self, _: bool) -> Result<Text<'a>, E> {
        Ok(Text(None))
    }

    fn visit_i64<E>(self, _: i64) -> Result<Text<'a>, E> {
        Ok(Text(None))
    }

    fn visit_u64<E>(self, _: u64) -> Result<Text<'a>, E> {
        Ok(Text(None))
    }

    fn visit_f64<E>(self, _: f64) -> Result<Text<'a>, E> {
        Ok(Text(None))
    }

    fn visit_unit<E>(self) -> Result<Text<'a>, E> {
        Ok(Text(None))
    }

    fn visit_none<E>(self) -> Result<Text<'a>, E> {
        Ok(Text(None))
    }

    fn visit_some<D: Deserializer<'de>>(self, deserializer: D) -> Result<Text<'a>, D::Error> {
        Text::deserialize(deserializer)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Text<'a>, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(Text(None))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Text<'a>, A::Error> {
        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(Text(None))
    }
}

/// A field that is read as `T` if it is a JSON object, and otherwise keeps only the fact that
/// it was not an object.
///
/// Every field of `T` must be a type that cannot fail, like [`Text`]. Then parsing cannot fail
/// as long as the value is an object.
#[derive(Debug)]
pub(crate) enum Object<T> {
    /// It was an object.
    Present(T),
    /// It was not an object.
    NotObject,
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(ObjectVisitor(PhantomData))
    }
}

struct ObjectVisitor<T>(PhantomData<fn() -> T>);

impl<'de, T: Deserialize<'de>> Visitor<'de> for ObjectVisitor<T> {
    type Value = Object<T>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any JSON value")
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Object<T>, A::Error> {
        T::deserialize(MapAccessDeserializer::new(map)).map(Object::Present)
    }

    fn visit_some<D: Deserializer<'de>>(self, deserializer: D) -> Result<Object<T>, D::Error> {
        Object::deserialize(deserializer)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Object<T>, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(Object::NotObject)
    }

    fn visit_bool<E>(self, _: bool) -> Result<Object<T>, E> {
        Ok(Object::NotObject)
    }

    fn visit_i64<E>(self, _: i64) -> Result<Object<T>, E> {
        Ok(Object::NotObject)
    }

    fn visit_u64<E>(self, _: u64) -> Result<Object<T>, E> {
        Ok(Object::NotObject)
    }

    fn visit_f64<E>(self, _: f64) -> Result<Object<T>, E> {
        Ok(Object::NotObject)
    }

    fn visit_str<E>(self, _: &str) -> Result<Object<T>, E> {
        Ok(Object::NotObject)
    }

    fn visit_unit<E>(self) -> Result<Object<T>, E> {
        Ok(Object::NotObject)
    }

    fn visit_none<E>(self) -> Result<Object<T>, E> {
        Ok(Object::NotObject)
    }
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;

    #[derive(Debug, Deserialize)]
    struct Inner<'a> {
        #[serde(borrow)]
        a: Option<Text<'a>>,
    }

    #[derive(Debug, Deserialize)]
    struct Outer<'a> {
        #[serde(borrow)]
        text: Option<Text<'a>>,
        #[serde(borrow)]
        inner: Option<Object<Inner<'a>>>,
    }

    fn parse(body: &str) -> Outer<'_> {
        serde_json::from_str(body).unwrap()
    }

    #[test]
    fn text_keeps_strings_and_forgets_everything_else() {
        assert_eq!(parse(r#"{"text":"1"}"#).text.unwrap().as_str(), Some("1"));
        for value in ["0", "1.5", "true", "[1,[2]]", r#"{"x":{"y":1}}"#] {
            let body = format!(r#"{{"text":{value}}}"#);
            assert_eq!(parse(&body).text.unwrap().as_str(), None, "{value}");
        }
        assert!(parse("{}").text.is_none());
        assert!(parse(r#"{"text":null}"#).text.is_none());
    }

    #[test]
    fn text_borrows_unless_the_string_has_escapes() {
        let plain = parse(r#"{"text":"삼성전자"}"#).text.unwrap();
        let escaped = parse(r#"{"text":"a\"b"}"#).text.unwrap();

        assert!(matches!(plain.0, Some(Cow::Borrowed("삼성전자"))));
        assert_eq!(escaped.as_str(), Some("a\"b"));
    }

    #[test]
    fn object_reads_objects_and_forgets_everything_else() {
        let present = parse(r#"{"inner":{"a":"x","b":[1]}}"#).inner.unwrap();
        assert!(matches!(
            present,
            Object::Present(Inner { a: Some(ref text) }) if text.as_str() == Some("x")
        ));

        for value in ["0", "\"s\"", "true", "[{\"a\":\"x\"}]"] {
            let body = format!(r#"{{"inner":{value}}}"#);
            assert!(
                matches!(parse(&body).inner, Some(Object::NotObject)),
                "{value}"
            );
        }
        assert!(parse(r#"{"inner":null}"#).inner.is_none());
    }
}
