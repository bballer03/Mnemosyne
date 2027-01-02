//! Names of the JDK's addresses, channels, big numbers and stack trace
//! elements (docs/parity/specs/P4-501-object-names.md). None of these goes back
//! through `object_name`, so a damaged dump cannot make them run in a circle.

use crate::hprof::{field_types, ClassId, FieldValue, ObjectId, ObjectKind};
use crate::snapshot::Snapshot;

use super::inspect::decimal;
use super::names::{fields, Fields};

/// A longer `BigInteger` (some 39,000 digits) has no name: writing it out takes
/// time that grows with the square of its length.
const MOST_WORDS: usize = 4096;

/// A `BigDecimal` with a larger scale either way has no name: its plain form
/// holds that many zeros.
const MOST_SCALE: i64 = 10_000;

/// `None` if `class` is not one named here.
pub(super) fn by_class<S: Snapshot>(
    snapshot: &S,
    id: ObjectId,
    class_id: ClassId,
    class: &str,
) -> Option<Option<String>> {
    let read = || fields(snapshot, id);
    Some(match class {
        "java.lang.StackTraceElement" => stack_trace_element(&read()?),
        "java.net.InetAddress" | "java.net.Inet6Address" => inet_address(snapshot, id),
        "java.net.InetAddress$InetAddressHolder" => ipv4_holder(&read()?),
        "java.net.Inet6Address$Inet6AddressHolder" => ipv6_holder(&read()?),
        "java.net.InetSocketAddress" => socket_address(snapshot, id),
        "java.net.InetSocketAddress$InetSocketAddressHolder" => socket_holder(&read()?),
        "sun.nio.ch.SocketChannelImpl" => channel(&read()?, class_id),
        "java.math.BigInteger" => big_integer(&read()?),
        "java.math.BigDecimal" => big_decimal(&read()?),
        "java.util.concurrent.atomic.DoubleAdder" => double_adder(&read()?),
        _ => return None,
    })
}

/// `Class.method() (File:line)`. No line is written for the numbers that mean
/// none, compiled or native.
fn stack_trace_element(fields: &Fields<'_, impl Snapshot>) -> Option<String> {
    let class = fields.text("declaringClass")?;
    let method = fields.text("methodName")?;
    let line = fields.long("lineNumber").filter(|&line| line > 0);
    let rest = match (fields.text("fileName"), line) {
        (Some(file), Some(line)) => format!(" ({file}:{line})"),
        (Some(file), None) => format!(" ({file})"),
        (None, Some(line)) => format!(" {line}"),
        (None, None) => String::new(),
    };
    Some(format!("{class}.{method}(){rest}"))
}

/// An IPv6 address keeps what it is called by in `holder6`, any other in
/// `holder`.
fn inet_address(snapshot: &impl Snapshot, id: ObjectId) -> Option<String> {
    let address = fields(snapshot, id)?;
    match address.reference("holder6") {
        Some(holder) => ipv6_holder(&fields(snapshot, holder)?),
        None => ipv4_holder(&fields(snapshot, address.reference("holder")?)?),
    }
}

/// `host/1.2.3.4`, or the address alone without a host name.
fn ipv4_holder(fields: &Fields<'_, impl Snapshot>) -> Option<String> {
    let bits = u32::try_from(fields.long("address")? & 0xffff_ffff).ok()?;
    let address = std::net::Ipv4Addr::from(bits).to_string();
    Some(match fields.text("hostName") {
        Some(host) => format!("{host}/{address}"),
        None => address,
    })
}

/// The eight groups in full, as Java writes them. As MAT: no scope.
fn ipv6_holder(fields: &Fields<'_, impl Snapshot>) -> Option<String> {
    let bytes = primitives(fields, "ipaddress", field_types::BYTE)?;
    if bytes.len() != 16 {
        return None;
    }
    let groups: Vec<String> = bytes
        .chunks_exact(2)
        .map(|pair| format!("{:x}", u16::from_be_bytes([pair[0], pair[1]])))
        .collect();
    Some(groups.join(":"))
}

fn socket_address(snapshot: &impl Snapshot, id: ObjectId) -> Option<String> {
    let holder = fields(snapshot, id)?.reference("holder")?;
    socket_holder(&fields(snapshot, holder)?)
}

/// The address's name and the port. As MAT: the host name of an address that
/// was never resolved is not shown.
fn socket_holder(fields: &Fields<'_, impl Snapshot>) -> Option<String> {
    let port = fields.long("port")?;
    let address = fields
        .reference("addr")
        .and_then(|id| inet_address(fields.snapshot, id))
        .unwrap_or_default();
    // An IPv6 address is set off from the port.
    let address = if address.contains(':') {
        match address.split_once('/') {
            Some((host, six)) => format!("{host}/[{six}]"),
            None => format!("[{address}]"),
        }
    } else {
        address
    };
    Some(format!("{address}:{port}"))
}

/// The state's word and both ends. As MAT: only the words of the older JDKs'
/// constants, so a state that a newer one renamed has none.
fn channel<S: Snapshot>(fields: &Fields<'_, S>, class_id: ClassId) -> Option<String> {
    let state = fields.long("state")?;
    let word = fields
        .snapshot
        .statics(class_id)
        .iter()
        .filter(|(_, value)| matches!(value, FieldValue::Int(v) if i64::from(*v) == state))
        .find_map(|(name, _)| match name.as_str() {
            "ST_UNINITIALIZED" => Some("uninitialized "),
            "ST_UNCONNECTED" => Some("unconnected "),
            "ST_PENDING" => Some("pending "),
            "ST_CONNECTED" => Some("connected "),
            "ST_KILLPENDING" => Some("kill pending "),
            "ST_KILLED" => Some("killed "),
            _ => None,
        })
        .unwrap_or("");
    let end = |name| {
        fields
            .reference(name)
            .and_then(|id| socket_address(fields.snapshot, id))
            .unwrap_or_default()
    };
    Some(format!(
        "{word}local={} remoteAddress={}",
        end("localAddress"),
        end("remoteAddress")
    ))
}

/// The bytes of the primitive array of type `of` in a field.
fn primitives(fields: &Fields<'_, impl Snapshot>, name: &str, of: u8) -> Option<Vec<u8>> {
    let object = fields.snapshot.object(fields.reference(name)?)?;
    let ObjectKind::PrimitiveArray {
        element_type,
        length,
    } = object.kind()
    else {
        return None;
    };
    // No data for an array that has elements means it was not retained.
    (element_type == of && (length == 0 || !object.field_data().is_empty()))
        .then(|| object.field_data().to_vec())
}

/// The decimal form, from the sign and the words, largest first.
fn big_integer(fields: &Fields<'_, impl Snapshot>) -> Option<String> {
    let sign = fields.long("signum")?;
    let bytes = primitives(fields, "mag", field_types::INT)?;
    if bytes.len() > MOST_WORDS * 4 {
        return None;
    }
    let words = bytes
        .chunks_exact(4)
        .map(|word| u32::from_be_bytes([word[0], word[1], word[2], word[3]]))
        .collect();
    let minus = if sign < 0 { "-" } else { "" };
    Some(format!("{minus}{}", digits(words)))
}

/// The number of these words, largest first, in decimal.
fn digits(mut words: Vec<u32>) -> String {
    const GROUP: u64 = 1_000_000_000;
    let mut groups = Vec::new();
    let mut from = 0;
    while from < words.len() {
        let mut rest = 0;
        for word in &mut words[from..] {
            let at = (rest << 32) | u64::from(*word);
            // The quotient fits, as `rest` is less than `GROUP`.
            *word = (at / GROUP) as u32;
            rest = at % GROUP;
        }
        groups.push(rest);
        while words.get(from) == Some(&0) {
            from += 1;
        }
    }
    // The last group taken is the first written, without leading zeros.
    let mut text = groups.pop().unwrap_or(0).to_string();
    for group in groups.iter().rev() {
        text.push_str(&format!("{group:09}"));
    }
    text
}

/// The plain form, without an exponent. A value too large for `intCompact`
/// keeps its digits in `intVal`.
fn big_decimal(fields: &Fields<'_, impl Snapshot>) -> Option<String> {
    let unscaled = match fields.reference("intVal") {
        Some(id) => big_integer(&self::fields(fields.snapshot, id)?),
        None => fields.long("intCompact").map(|value| value.to_string()),
    };
    // `Long.MIN_VALUE` there means the digits are in `intVal`.
    plain(&unscaled?, fields.long("scale")?)
}

fn plain(unscaled: &str, scale: i64) -> Option<String> {
    if !(-MOST_SCALE..=MOST_SCALE).contains(&scale) {
        return None;
    }
    let (minus, digits) = match unscaled.strip_prefix('-') {
        Some(digits) => ("-", digits),
        None => ("", unscaled),
    };
    let places = usize::try_from(scale.unsigned_abs()).ok()?;
    Some(if scale <= 0 {
        let zeros = if digits == "0" { 0 } else { places };
        format!("{minus}{digits}{}", "0".repeat(zeros))
    } else {
        let digits = format!("{digits:0>width$}", width = places + 1);
        let (whole, part) = digits.split_at(digits.len() - places);
        format!("{minus}{whole}.{part}")
    })
}

/// The base and the cells, each a double kept as its bits.
fn double_adder(adder: &Fields<'_, impl Snapshot>) -> Option<String> {
    let double = |bits: i64| f64::from_bits(bits as u64);
    let mut sum = double(adder.long("base")?);
    if let Some(cells) = adder.reference("cells") {
        let cells = adder.snapshot.number_of(cells)?;
        for cell in adder.snapshot.elements(cells).flatten() {
            sum += double(fields(adder.snapshot, cell)?.long("value")?);
        }
    }
    Some(decimal(sum))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digits_of_words() {
        assert_eq!(digits(Vec::new()), "0");
        assert_eq!(digits(vec![1, 0]), "4294967296");
        assert_eq!(digits(vec![0, 1_000_000_000]), "1000000000");
        assert_eq!(digits(vec![u32::MAX; 4]), u128::MAX.to_string());
    }

    #[test]
    fn plain_form() {
        let plain = |unscaled, scale| plain(unscaled, scale).unwrap();
        assert_eq!(plain("1", -5), "100000");
        assert_eq!(plain("0", -3), "0");
        assert_eq!(plain("0", 3), "0.000");
        assert_eq!(plain("-12", 12), "-0.000000000012");
        assert_eq!(plain("150", 2), "1.50");
        assert_eq!(super::plain("1", MOST_SCALE + 1), None);
    }
}
