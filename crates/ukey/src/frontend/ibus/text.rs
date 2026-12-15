//! `IBusText` theo cách ibus tuần tự hóa object (`IBusSerializable`) thành variant D-Bus:
//! `("IBusText", {}, chữ, <("IBusAttrList", {}, [<("IBusAttribute", {}, kiểu, giá trị, đầu, cuối)>])>)`.

use std::collections::HashMap;

use zbus::zvariant::{self, StructureBuilder, Value};

/// `IBUS_ATTR_TYPE_UNDERLINE` và `IBUS_ATTR_UNDERLINE_SINGLE`.
const ATTR_TYPE_UNDERLINE: u32 = 1;
const ATTR_UNDERLINE_SINGLE: u32 = 1;

/// Phần đầu chung của mọi object ibus: tên kiểu và bảng đính kèm (rỗng).
fn object(name: &'static str) -> StructureBuilder<'static> {
    StructureBuilder::new()
        .add_field(name)
        .add_field(HashMap::<String, Value<'static>>::new())
}

/// `text` thành `IBusText`; `underline` thì gạch chân cả chuỗi (vị trí tính bằng ký tự).
pub(super) fn ibus_text(text: &str, underline: bool) -> zvariant::Result<Value<'static>> {
    let chars = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
    let mut attrs: Vec<Value<'static>> = Vec::new();
    if underline && chars > 0 {
        let attr = object("IBusAttribute")
            .add_field(ATTR_TYPE_UNDERLINE)
            .add_field(ATTR_UNDERLINE_SINGLE)
            .add_field(0u32)
            .add_field(chars)
            .build()?;
        attrs.push(Value::from(attr));
    }
    let list = object("IBusAttrList").add_field(attrs).build()?;
    let text = object("IBusText")
        .add_field(text.to_owned())
        .add_field(Value::from(list))
        .build()?;
    Ok(Value::from(text))
}

#[cfg(test)]
mod tests {
    use super::ibus_text;

    #[test]
    fn serializes_like_ibus() {
        let value = ibus_text("việt", true).unwrap();
        assert_eq!(value.value_signature().to_string(), "(sa{sv}sv)");
        let shown = format!("{value}");
        assert!(shown.contains("\"IBusText\""), "{shown}");
        assert!(shown.contains("\"việt\""), "{shown}");
        assert!(shown.contains("\"IBusAttribute\""), "{shown}");
        // Gạch chân từ ký tự 0 tới 4 (không phải byte).
        assert!(
            shown.contains("uint32 1, uint32 1, uint32 0, uint32 4"),
            "{shown}"
        );

        let plain = format!("{}", ibus_text("", false).unwrap());
        assert!(!plain.contains("IBusAttribute"), "{plain}");
    }
}
