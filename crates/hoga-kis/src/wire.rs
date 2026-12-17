//! 증권사 응답을 너그럽게 읽는 타입.
//!
//! 증권사 응답은 믿지 않는다. 항목의 타입이 예상과 달라도 해석 전체가 실패하지 않도록,
//! 값을 받되 쓸 수 있는 모양인지는 쓰는 쪽에서 판단한다. 문자열은 가능하면 본문에서
//! 빌려 오므로 항목마다 할당하지 않는다.

use std::borrow::Cow;
use std::fmt;
use std::marker::PhantomData;

use serde::de::value::MapAccessDeserializer;
use serde::de::{Deserialize, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};

/// 문자열이면 그 값을, 아니면 문자열이 아니었다는 사실만 남기는 항목.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Text<'a>(Option<Cow<'a, str>>);

impl Text<'_> {
    /// 문자열이었으면 그 값.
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
        f.write_str("아무 JSON 값")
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

/// JSON 객체이면 `T`로 읽고, 아니면 객체가 아니었다는 사실만 남기는 항목.
///
/// `T`는 모든 항목이 [`Text`]처럼 실패하지 않는 타입이어야 한다. 그래야 객체이기만 하면
/// 해석이 실패하지 않는다.
#[derive(Debug)]
pub(crate) enum Object<T> {
    /// 객체였다.
    Present(T),
    /// 객체가 아니었다.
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
        f.write_str("아무 JSON 값")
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
