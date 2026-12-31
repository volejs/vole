use std::{collections::HashSet, sync::Arc};

use libffi::middle::{Arg, Type as FfiType};
use rquickjs::{Array, Class, Ctx, Exception, Result, Value, class::Trace};

use super::NativeType;

const MAX_FIELDS: usize = 256;
const MAX_DEPTH: usize = 32;
const MAX_ELEMENTS: usize = 4096;

pub(super) struct StructSpec {
    fields: Vec<(String, NativeType)>,
    offsets: Vec<usize>,
    pub(super) size: usize,
    pub(super) alignment: usize,
    depth: usize,
    elements: usize,
}

impl StructSpec {
    pub(super) fn ffi_type(&self) -> FfiType {
        FfiType::structure(self.fields.iter().map(|(_, ty)| ty.ffi_type()))
    }

    // Copy only C fields. Padding in native structs may be uninitialized.
    // The caller supplies valid, non-overlapping regions of at least `size` bytes.
    pub(super) unsafe fn copy_fields(&self, src: *const u8, dst: *mut u8) {
        for ((_, ty), &offset) in self.fields.iter().zip(&self.offsets) {
            let source = unsafe { src.add(offset) };
            let target = unsafe { dst.add(offset) };
            if let NativeType::Struct(nested) = ty {
                unsafe { nested.copy_fields(source, target) };
            } else {
                let size = match ty {
                    NativeType::Bool | NativeType::I8 | NativeType::U8 => 1,
                    NativeType::I16 | NativeType::U16 => 2,
                    NativeType::I32 | NativeType::U32 | NativeType::F32 => 4,
                    NativeType::I64 | NativeType::U64 | NativeType::F64 => 8,
                    NativeType::Usize
                    | NativeType::Isize
                    | NativeType::Pointer
                    | NativeType::String => std::mem::size_of::<usize>(),
                    NativeType::Void | NativeType::Struct(_) => unreachable!(),
                };
                unsafe { std::ptr::copy_nonoverlapping(source, target, size) };
            }
        }
    }
}

#[rquickjs::class]
#[derive(Trace, rquickjs::JsLifetime)]
pub(super) struct StructType {
    #[qjs(skip_trace)]
    pub(super) spec: Arc<StructSpec>,
}

#[rquickjs::methods(rename_all = "camelCase")]
impl<'js> StructType {
    #[qjs(get)]
    fn size(&self) -> f64 {
        self.spec.size as f64
    }

    #[qjs(get)]
    fn alignment(&self) -> f64 {
        self.spec.alignment as f64
    }

    fn offset_of(&self, ctx: Ctx<'js>, name: String) -> Result<f64> {
        self.spec
            .fields
            .iter()
            .position(|(field, _)| field == &name)
            .map(|index| self.spec.offsets[index] as f64)
            .ok_or_else(|| Exception::throw_type(&ctx, "Unknown struct field"))
    }
}

pub(super) fn define<'js>(
    ctx: Ctx<'js>,
    fields: Vec<Array<'js>>,
) -> Result<Class<'js, StructType>> {
    if fields.is_empty() || fields.len() > MAX_FIELDS {
        return Err(Exception::throw_range(
            &ctx,
            "Struct must have between 1 and 256 fields",
        ));
    }
    let mut names = HashSet::new();
    let mut parsed = Vec::with_capacity(fields.len());
    let mut depth = 1usize;
    let mut elements = 1usize;
    for field in fields {
        if field.len() != 2 {
            return Err(Exception::throw_type(
                &ctx,
                "Each struct field must be a [name, type] pair",
            ));
        }
        let name: String = field.get(0)?;
        if name.is_empty() || !names.insert(name.clone()) {
            return Err(Exception::throw_type(
                &ctx,
                "Struct field names must be nonempty and unique",
            ));
        }
        let value: Value = field.get(1)?;
        let ty = NativeType::parse(&ctx, &value)?;
        if matches!(ty, NativeType::Void) {
            return Err(Exception::throw_type(
                &ctx,
                "Struct fields cannot have type void",
            ));
        }
        if let NativeType::Struct(ref nested) = ty {
            depth = depth.max(nested.depth + 1);
            if depth > MAX_DEPTH {
                return Err(Exception::throw_range(
                    &ctx,
                    "Struct nesting limit exceeded",
                ));
            }
            elements = elements
                .checked_add(nested.elements)
                .ok_or_else(|| Exception::throw_range(&ctx, "Struct is too complex"))?;
        } else {
            elements += 1;
        }
        if elements > MAX_ELEMENTS {
            return Err(Exception::throw_range(&ctx, "Struct is too complex"));
        }
        parsed.push((name, ty));
    }
    let ty = FfiType::structure(parsed.iter().map(|(_, ty)| ty.ffi_type()));
    let mut offsets = vec![0usize; parsed.len()];
    // Safety: `ty` is a live libffi struct type with one offset per field.
    let status = unsafe {
        libffi::raw::ffi_get_struct_offsets(
            libffi::low::ffi_abi_FFI_DEFAULT_ABI,
            ty.as_raw_ptr(),
            offsets.as_mut_ptr(),
        )
    };
    if status != libffi::raw::ffi_status_FFI_OK {
        return Err(Exception::throw_type(
            &ctx,
            "libffi could not lay out this struct",
        ));
    }
    // Safety: libffi initialized the type after a successful layout call.
    let (size, alignment) = unsafe {
        (
            (*ty.as_raw_ptr()).size,
            (*ty.as_raw_ptr()).alignment as usize,
        )
    };
    if size == 0
        || size > isize::MAX as usize
        || size as u64 > 9_007_199_254_740_991
        || alignment == 0
        || alignment > 16
    {
        return Err(Exception::throw_range(
            &ctx,
            "Unsupported struct size or alignment",
        ));
    }
    Class::instance(
        ctx,
        StructType {
            spec: Arc::new(StructSpec {
                fields: parsed,
                offsets,
                size,
                alignment,
                depth,
                elements,
            }),
        },
    )
}

#[repr(C, align(16))]
#[derive(Clone, Copy)]
struct AlignedBytes([u8; 16]);

pub(super) struct StructBytes {
    bytes: Box<[AlignedBytes]>,
    size: usize,
}

impl StructBytes {
    pub(super) fn new(ctx: &Ctx<'_>, size: usize) -> Result<Self> {
        let capacity = size
            .max(std::mem::size_of::<usize>())
            .max(1)
            .checked_add(15)
            .ok_or_else(|| Exception::throw_range(ctx, "Struct size is too large"))?
            / 16;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(capacity)
            .map_err(|_| Exception::throw_range(ctx, "Struct allocation failed"))?;
        bytes.resize(capacity, AlignedBytes([0; 16]));
        Ok(Self {
            bytes: bytes.into_boxed_slice(),
            size,
        })
    }
    pub(super) fn as_ptr(&self) -> *const u8 {
        self.bytes.as_ptr().cast()
    }
    pub(super) fn as_arg(&self) -> Arg<'_> {
        Arg::new(&self.bytes[0])
    }
    pub(super) fn as_mut_ptr(&mut self) -> *mut u8 {
        self.bytes.as_mut_ptr().cast()
    }
    pub(super) fn size(&self) -> usize {
        self.size
    }
}
