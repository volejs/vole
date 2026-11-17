use std::ops::RangeInclusive;

use rquickjs::{
    Array, ArrayBuffer, Class, Coerced, Ctx, Exception, FromJs, Result, Symbol, TypedArray, Value,
    atom::PredefinedAtom, class::Trace, function::Opt,
};
use vole_core::{
    array_buffer::shared_array_buffer_view,
    bytes::ObjectBytes,
    primordials::{BasePrimordials, Primordial},
    promise::PromisePrimordials,
    result::ResultExt,
    string::get_lossy_string,
};
use vole_global_streams::{
    CancelAlgorithm, PullAlgorithm, ReadableStream, ReadableStreamControllerClass,
    readable_byte_stream_controller_close_stream,
    readable_byte_stream_controller_enqueue_bytes_borrowed,
};

use super::file::File;

static CONSTRUCT_ERROR: &str =
    "Failed to construct 'Blob': The provided value cannot be converted to a sequence.";

#[derive(Clone, Copy)]
enum EndingType {
    Native,
    Transparent,
}

#[cfg(windows)]
const LINE_ENDING: &[u8] = b"\r\n";
#[cfg(not(windows))]
const LINE_ENDING: &[u8] = b"\n";

#[rquickjs::class]
#[derive(Trace, Clone, rquickjs::JsLifetime)]
pub struct Blob<'js> {
    data: ArrayBuffer<'js>,
    mime_type: String,
}

fn normalize_type(mut mime_type: String) -> String {
    static VALID_RANGE: RangeInclusive<u8> = 0x0020..=0x007E;

    let bytes = unsafe { mime_type.as_bytes_mut() };
    for byte in bytes {
        if !VALID_RANGE.contains(byte) {
            return String::new();
        }
        byte.make_ascii_lowercase();
    }
    mime_type
}

#[rquickjs::methods]
impl<'js> Blob<'js> {
    #[qjs(constructor)]
    pub fn new(ctx: Ctx<'js>, parts: Opt<Value<'js>>, options: Opt<Value<'js>>) -> Result<Self> {
        let mut endings = EndingType::Transparent;
        let mut mime_type = String::new();

        if let Some(opts) = options.0 {
            if let Some(v) = opts.as_object() {
                if let Some(x) = v.get::<_, Option<Coerced<String>>>("type")? {
                    mime_type = normalize_type(x.to_string());
                }
                if let Some(Coerced(endings_opt)) =
                    v.get::<_, Option<Coerced<String>>>("endings")?
                {
                    if endings_opt == "native" {
                        endings = EndingType::Native;
                    } else if endings_opt != "transparent" {
                        return Err(Exception::throw_type(
                            &ctx,
                            r#"expected 'endings' to be either 'transparent' or 'native'"#,
                        ));
                    }
                }
            }
        }

        let bytes = if let Some(parts) = parts.0 {
            bytes_from_parts(&ctx, parts, endings)?
        } else {
            Vec::new()
        };
        let data = ArrayBuffer::new(ctx, bytes)?;

        Ok(Self { data, mime_type })
    }

    #[qjs(get)]
    pub fn size(&self) -> usize {
        self.data.len()
    }

    #[qjs(get, rename = "type")]
    pub fn mime_type(&self) -> String {
        self.mime_type.clone()
    }

    pub async fn text(&self) -> String {
        String::from_utf8_lossy(self.as_bytes()).to_string()
    }

    #[qjs(rename = "arrayBuffer")]
    pub async fn array_buffer(&self, ctx: Ctx<'js>) -> Result<ArrayBuffer<'js>> {
        ArrayBuffer::new_copy(ctx, self.as_bytes())
    }

    pub async fn bytes(&self, ctx: Ctx<'js>) -> Result<Value<'js>> {
        let ab = ArrayBuffer::new_copy(ctx, self.as_bytes())?;
        TypedArray::<u8>::from_arraybuffer(ab).map(|t| t.into_value())
    }

    pub fn slice(
        &self,
        ctx: Ctx<'js>,
        start: Opt<isize>,
        end: Opt<isize>,
        content_type: Opt<String>,
    ) -> Result<Blob<'js>> {
        let bytes = self.as_bytes();
        let len = bytes.len();
        let start = start.0.unwrap_or_default();
        let start = if start < 0 {
            (len as isize + start).max(0) as usize
        } else {
            len.min(start as usize)
        };
        let end = end.0.unwrap_or(len as isize);
        let end = if end < 0 {
            (len as isize + end).max(0) as usize
        } else {
            len.min(end as usize)
        };
        let data = shared_array_buffer_view(&ctx, &self.data, start, end.saturating_sub(start))?;
        let mime_type = content_type.0.map(normalize_type).unwrap_or_default();
        Ok(Blob { mime_type, data })
    }

    pub fn stream(&self, ctx: Ctx<'js>) -> Result<Value<'js>> {
        let data = self.data.clone();
        let pull = PullAlgorithm::from_fn_once(
            move |ctx: Ctx<'js>, controller: ReadableStreamControllerClass<'js>| {
                let ctrl = match controller {
                    ReadableStreamControllerClass::ReadableStreamByteController(c) => c,
                    _ => return Err(Exception::throw_type(&ctx, "Expected byte controller")),
                };
                let len = data.len();
                if len != 0 {
                    let view = shared_array_buffer_view(&ctx, &data, 0, len)?;
                    readable_byte_stream_controller_enqueue_bytes_borrowed(
                        ctx.clone(),
                        ctrl.clone(),
                        view,
                    )?;
                }
                readable_byte_stream_controller_close_stream(ctx.clone(), ctrl)?;
                Ok(PromisePrimordials::get(&ctx)?
                    .promise_resolved_with_undefined
                    .clone())
            },
        );
        let stream = ReadableStream::from_byte_pull_algorithm(
            ctx,
            pull,
            CancelAlgorithm::ReturnPromiseUndefined,
        )?;
        Ok(stream.into_value())
    }

    #[qjs(prop, rename = PredefinedAtom::SymbolToStringTag, configurable)]
    pub fn to_string_tag() -> &'static str {
        stringify!(Blob)
    }

    #[qjs(static, rename = PredefinedAtom::SymbolHasInstance)]
    pub fn has_instance(value: Value<'js>) -> bool {
        if let Some(obj) = value.as_object() {
            return obj.instance_of::<Self>() || obj.instance_of::<File>();
        }
        false
    }
}

impl<'js> Blob<'js> {
    pub fn from_bytes(ctx: &Ctx<'js>, data: Vec<u8>, content_type: Option<String>) -> Result<Self> {
        let mime_type = content_type.map(normalize_type).unwrap_or_default();
        let data = ArrayBuffer::new(ctx.clone(), data)?;
        Ok(Self { mime_type, data })
    }

    pub fn get_bytes(&self) -> Vec<u8> {
        self.as_bytes().to_vec()
    }

    pub fn array_buffer_ref(&self) -> ArrayBuffer<'js> {
        self.data.clone()
    }

    pub fn as_bytes(&self) -> &[u8] {
        // Safety: Blob storage is private and its shared views are immutable.
        unsafe { self.data.as_bytes() }.unwrap_or(&[])
    }
}

fn bytes_from_parts<'js>(
    ctx: &Ctx<'js>,
    parts: Value<'js>,
    endings: EndingType,
) -> Result<Vec<u8>> {
    let array = if let Some(obj) = parts.as_object() {
        if obj.contains_key(Symbol::iterator(ctx.clone()))? {
            BasePrimordials::get(ctx)?
                .function_array_from
                .call((parts.clone(),))?
        } else {
            parts
                .into_array()
                .ok_or_else(|| Exception::throw_type(ctx, CONSTRUCT_ERROR))?
        }
    } else {
        return Err(Exception::throw_type(ctx, CONSTRUCT_ERROR));
    };

    let mut data = Vec::new();
    for elem in array.iter::<Value>() {
        let elem = elem?;
        if let Some(arr) = elem.as_array() {
            let string = array_to_string(arr)?;
            data.extend_from_slice(string.as_bytes());
            continue;
        }
        if let Some(object) = elem.as_object() {
            if let Some(x) = Class::<Blob>::from_object(object) {
                data.extend_from_slice(x.borrow().as_bytes());
                continue;
            }
            if let Some(x) = Class::<File>::from_object(object) {
                let file = x.borrow();
                let end = Some(file.size().try_into().or_throw(ctx)?);
                let mime_type = Some(file.mime_type());
                let sub = file.slice(ctx.clone(), Opt(Some(0)), Opt(end), Opt(mime_type))?;
                data.extend_from_slice(sub.as_bytes());
                continue;
            }
            if let Ok(x) = ObjectBytes::from(ctx, &elem) {
                data.extend_from_slice(x.as_bytes(ctx).map_err(|_| {
                    Exception::throw_type(ctx, "Cannot create a blob with detached buffer")
                })?);
                continue;
            }
            if let Some(x) = ArrayBuffer::from_object(object.clone()) {
                // Safety: copy before running any further JS.
                data.extend_from_slice(unsafe { x.as_bytes() }.ok_or_else(|| {
                    Exception::throw_type(ctx, "Cannot create a blob with detached buffer")
                })?);
                continue;
            }
        }

        let string = if elem.is_string() {
            get_lossy_string(elem)?
        } else {
            Coerced::<String>::from_js(ctx, elem)?.0
        };
        append_string(&mut data, &string, endings);
    }
    Ok(data)
}

fn append_string(data: &mut Vec<u8>, string: &str, endings: EndingType) {
    if let EndingType::Transparent = endings {
        data.extend_from_slice(string.as_bytes());
        return;
    }

    let len = string.len();
    data.reserve(len);

    let bytes = string.as_bytes();
    let mut iter = bytes.iter();

    let mut start = 0usize;
    let mut i = 0usize;
    let line_ending_is_n = LINE_ENDING[0] == b'\n';

    while let Some(byte) = iter.next() {
        if byte == &b'\r' {
            if let Some(next_byte) = iter.next() {
                data.extend(&bytes[start..i]);
                i += 1;
                start = i + 1;
                if next_byte != &b'\n' {
                    data.extend([b'\r', *next_byte]);
                } else {
                    data.extend(LINE_ENDING);
                }
            }
        } else if byte == &b'\n' && !line_ending_is_n {
            data.extend(&bytes[start..i]);
            data.extend(LINE_ENDING);
            start = i + 1;
        };
        i += 1;
    }

    if start < len {
        data.extend(&bytes[start..len]);
    }
}

fn array_to_string(array: &Array) -> Result<String> {
    let mut itoa_buffer = itoa::Buffer::new();
    let mut ryu_buffer = ryu::Buffer::new();

    let parts = array
        .clone()
        .into_iter()
        .map(|value| {
            let value = value?;
            if let Some(string) = value.as_string() {
                Ok(string.to_string()?)
            } else if let Some(number) = value.as_int() {
                Ok(itoa_buffer.format(number).to_string())
            } else if let Some(number) = value.as_float() {
                Ok(ryu_buffer.format(number).to_string())
            } else {
                Ok(String::new())
            }
        })
        .collect::<Result<Vec<_>>>()?;

    Ok(parts.join(","))
}
