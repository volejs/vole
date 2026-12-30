use std::collections::{HashMap, HashSet};

use rquickjs::{
    Array, ArrayBuffer, Ctx, Exception, Function, JsLifetime, Object, Result, Type, Value,
    atom::PredefinedAtom,
    function::{Opt, This},
};
use vole_core::{
    error::{dom_exception_name, throw_dom_exception},
    primordials::{BasePrimordials, Primordial},
};

pub fn init(ctx: &Ctx) -> Result<()> {
    BasePrimordials::init(ctx)?;
    CloneIntrinsics::init(ctx)?;
    let globals = ctx.globals();
    globals.set(
        "structuredClone",
        Function::new(ctx.clone(), structured_clone)?,
    )?;
    Ok(())
}

#[derive(JsLifetime)]
struct CloneIntrinsics<'js> {
    collect: Function<'js>,
    buffer_info: Function<'js>,
    make_buffer: Function<'js>,
    resize_buffer: Function<'js>,
    view_info: Function<'js>,
}

impl<'js> Primordial<'js> for CloneIntrinsics<'js> {
    fn new(ctx: &Ctx<'js>) -> Result<Self> {
        let helpers: Object = ctx.eval(r#"(() => {
          const apply = Reflect.apply;
          const descriptor = Object.getOwnPropertyDescriptor;
          const AB = ArrayBuffer, DV = DataView;
          const abp = AB.prototype, dvp = DV.prototype;
          const tap = Object.getPrototypeOf(Uint8Array.prototype);
          const get = (proto, key) => descriptor(proto, key).get;
          const detached = get(abp, 'detached'), resizable = get(abp, 'resizable');
          const max = get(abp, 'maxByteLength'), resize = abp.resize;
          const tag = get(tap, Symbol.toStringTag), buffer = get(tap, 'buffer');
          const offset = get(tap, 'byteOffset'), length = get(tap, 'length');
          const validateTypedArray = tap.values;
          const dvBuffer = get(dvp, 'buffer'), dvOffset = get(dvp, 'byteOffset');
          const dvLength = get(dvp, 'byteLength');
          const constructors = { Int8Array, Uint8Array, Uint8ClampedArray, Int16Array,
            Uint16Array, Int32Array, Uint32Array, Float32Array, Float64Array,
            BigInt64Array, BigUint64Array };
          if (typeof Float16Array === 'function') constructors.Float16Array = Float16Array;
          return {
            collect: value => [...value],
            bufferInfo(value) {
              try { return [true, apply(detached, value, []), apply(resizable, value, []), apply(max, value, [])]; }
              catch { return [false]; }
            },
            makeBuffer: (size, resizable, max) => resizable ? new AB(size, {maxByteLength: max}) : new AB(size),
            resizeBuffer: (value, size) => apply(resize, value, [size]),
            viewInfo(value) {
              const name = apply(tag, value, []);
              if (name !== undefined) {
                apply(validateTypedArray, value, []);
                return [apply(buffer, value, []), apply(offset, value, []), apply(length, value, []), constructors[name]];
              }
              return [apply(dvBuffer, value, []), apply(dvOffset, value, []), apply(dvLength, value, []), DV];
            }
          };
        })()"#)?;
        Ok(Self {
            collect: helpers.get("collect")?,
            buffer_info: helpers.get("bufferInfo")?,
            make_buffer: helpers.get("makeBuffer")?,
            resize_buffer: helpers.get("resizeBuffer")?,
            view_info: helpers.get("viewInfo")?,
        })
    }
}

fn structured_clone<'js>(
    ctx: Ctx<'js>,
    value: Value<'js>,
    options: Opt<Value<'js>>,
) -> Result<Value<'js>> {
    let transfers = prepare_transfer(&ctx, options.0.as_ref())?;
    let mut state = CloneState::default();
    for (source, target) in &transfers {
        state.transfers.insert(source.as_value().clone());
        state
            .seen
            .insert(source.as_value().clone(), target.as_value().clone());
    }
    let result = clone_value(&ctx, value, &mut state)?;
    finish_transfer(&ctx, transfers)?;
    Ok(result)
}

#[derive(Default)]
struct CloneState<'js> {
    seen: HashMap<Value<'js>, Value<'js>>,
    transfers: HashSet<Value<'js>>,
}

fn clone_value<'js>(
    ctx: &Ctx<'js>,
    value: Value<'js>,
    state: &mut CloneState<'js>,
) -> Result<Value<'js>> {
    match value.type_of() {
        Type::Symbol
        | Type::Function
        | Type::Constructor
        | Type::Promise
        | Type::Proxy
        | Type::Module => throw_dom_exception(
            ctx,
            dom_exception_name::DATA_CLONE,
            "Value cannot be cloned",
        ),
        Type::Array => clone_array(ctx, value, state),
        Type::Object | Type::Exception => clone_object_like(ctx, value, state),
        _ => Ok(value),
    }
}

fn clone_array<'js>(
    ctx: &Ctx<'js>,
    value: Value<'js>,
    state: &mut CloneState<'js>,
) -> Result<Value<'js>> {
    if let Some(existing) = seen_value(&value, state) {
        return Ok(existing);
    }

    let source = value.as_array().expect("value checked as array");
    let target = Array::new(ctx.clone())?;
    state
        .seen
        .insert(value.clone(), target.clone().into_value());

    target.as_object().set("length", source.len())?;

    clone_string_properties(
        ctx,
        &source.clone().into_object(),
        &target.clone().into_object(),
        state,
    )?;
    Ok(target.into_value())
}

fn clone_object_like<'js>(
    ctx: &Ctx<'js>,
    value: Value<'js>,
    state: &mut CloneState<'js>,
) -> Result<Value<'js>> {
    if let Some(existing) = seen_value(&value, state) {
        return Ok(existing);
    }

    if let Some(array_buffer) = as_array_buffer(ctx, &value)? {
        let cloned = copy_array_buffer(ctx, &array_buffer)?.into_value();
        state.seen.insert(value, cloned.clone());
        return Ok(cloned);
    }

    let object = value.as_object().expect("value checked as object");
    let primordials = BasePrimordials::get(ctx)?;

    if object.is_instance_of(&primordials.constructor_date) {
        return object_constructor_clone(ctx, object, &value, state, true);
    }
    if object.is_instance_of(&primordials.constructor_regexp) {
        return object_constructor_clone(ctx, object, &value, state, true);
    }
    if object.is_instance_of(&primordials.constructor_set) {
        return clone_set(ctx, object, &value, state);
    }
    if object.is_instance_of(&primordials.constructor_map) {
        return clone_map(ctx, object, &value, state);
    }
    if primordials
        .function_array_buffer_is_view
        .call::<_, bool>((value.clone(),))?
    {
        return clone_array_buffer_view(ctx, object, &value, state);
    }

    if value.is_error() || is_dom_exception(ctx, object)? {
        return clone_error_like(ctx, object, &value, state);
    }

    clone_plain_object(ctx, object, &value, state)
}

fn clone_plain_object<'js>(
    ctx: &Ctx<'js>,
    source: &Object<'js>,
    original: &Value<'js>,
    state: &mut CloneState<'js>,
) -> Result<Value<'js>> {
    let target = Object::new(ctx.clone())?;
    state
        .seen
        .insert(original.clone(), target.clone().into_value());
    clone_string_properties(ctx, source, &target, state)?;
    Ok(target.into_value())
}

fn clone_error_like<'js>(
    ctx: &Ctx<'js>,
    source: &Object<'js>,
    original: &Value<'js>,
    state: &mut CloneState<'js>,
) -> Result<Value<'js>> {
    let name = source
        .get::<_, String>("name")
        .unwrap_or_else(|_| "Error".to_string());
    let message = source.get::<_, String>("message").unwrap_or_default();

    let target: Value<'js> = if name.ends_with("Error") && name != "Error" {
        match ctx
            .globals()
            .get::<_, rquickjs::function::Constructor>(name.as_str())
        {
            Ok(ctor) => ctor.construct((message.clone(),))?,
            Err(_) => BasePrimordials::get(ctx)?
                .constructor_error
                .construct((message.clone(),))?,
        }
    } else if is_dom_exception(ctx, source)? {
        match ctx
            .globals()
            .get::<_, rquickjs::function::Constructor>("DOMException")
        {
            Ok(ctor) => ctor.construct((message.clone(), name.clone()))?,
            Err(_) => BasePrimordials::get(ctx)?
                .constructor_error
                .construct((message.clone(),))?,
        }
    } else {
        BasePrimordials::get(ctx)?
            .constructor_error
            .construct((message.clone(),))?
    };

    state.seen.insert(original.clone(), target.clone());
    if let Some(target_object) = target.as_object() {
        clone_string_properties(ctx, source, target_object, state)?;
    }
    Ok(target)
}

fn object_constructor_clone<'js>(
    ctx: &Ctx<'js>,
    object: &Object<'js>,
    original: &Value<'js>,
    state: &mut CloneState<'js>,
    clone_props: bool,
) -> Result<Value<'js>> {
    let ctor: rquickjs::function::Constructor = object.get(PredefinedAtom::Constructor)?;
    let target: Value<'js> = ctor.construct((object.clone(),))?;
    state.seen.insert(original.clone(), target.clone());
    if clone_props {
        if let Some(target_object) = target.as_object() {
            clone_string_properties(ctx, object, target_object, state)?;
        }
    }
    Ok(target)
}

fn clone_array_buffer_view<'js>(
    ctx: &Ctx<'js>,
    object: &Object<'js>,
    original: &Value<'js>,
    state: &mut CloneState<'js>,
) -> Result<Value<'js>> {
    let info: Array = match CloneIntrinsics::get(ctx)?.view_info.call((object.clone(),)) {
        Ok(info) => info,
        Err(rquickjs::Error::Exception) => {
            let _ = ctx.catch();
            return throw_dom_exception(
                ctx,
                dom_exception_name::DATA_CLONE,
                "ArrayBuffer view is detached or out of bounds",
            );
        }
        Err(error) => return Err(error),
    };
    let buffer: Value = info.get(0)?;
    let offset: usize = info.get(1)?;
    let length: usize = info.get(2)?;
    let ctor: rquickjs::function::Constructor = info.get(3)?;
    if state.transfers.contains(&buffer) {
        let source = as_array_buffer(ctx, &buffer)?.expect("validated transfer buffer");
        let target = ArrayBuffer::from_value(state.seen.get(&buffer).unwrap().clone())
            .expect("transfer target is an ArrayBuffer");
        if target.len() != source.len() {
            CloneIntrinsics::get(ctx)?
                .resize_buffer
                .call::<_, ()>((target, source.len()))?;
        }
    }
    let cloned_buffer = clone_value(ctx, buffer, state)?;
    let target: Value<'js> = ctor.construct((cloned_buffer, offset, length))?;
    state.seen.insert(original.clone(), target.clone());
    Ok(target)
}

fn clone_set<'js>(
    ctx: &Ctx<'js>,
    object: &Object<'js>,
    original: &Value<'js>,
    state: &mut CloneState<'js>,
) -> Result<Value<'js>> {
    let ctor = BasePrimordials::get(ctx)?.constructor_set.clone();
    let target: Object<'js> = ctor.construct(())?;
    state
        .seen
        .insert(original.clone(), target.clone().into_value());

    let values: Array<'js> = BasePrimordials::get(ctx)?
        .function_array_from
        .call((object.clone(),))?;
    let add: Function<'js> = target.get("add")?;
    for value in values.iter::<Value<'js>>() {
        add.call::<_, Value>((This(target.clone()), clone_value(ctx, value?, state)?))?;
    }

    Ok(target.into_value())
}

fn clone_map<'js>(
    ctx: &Ctx<'js>,
    object: &Object<'js>,
    original: &Value<'js>,
    state: &mut CloneState<'js>,
) -> Result<Value<'js>> {
    let ctor = BasePrimordials::get(ctx)?.constructor_map.clone();
    let target: Object<'js> = ctor.construct(())?;
    state
        .seen
        .insert(original.clone(), target.clone().into_value());

    let entries: Array<'js> = BasePrimordials::get(ctx)?
        .function_array_from
        .call((object.clone(),))?;
    let set: Function<'js> = target.get("set")?;
    for entry in entries.iter::<Array<'js>>() {
        let entry = entry?;
        let key: Value<'js> = entry.get(0)?;
        let value: Value<'js> = entry.get(1)?;
        set.call::<_, Value>((
            This(target.clone()),
            clone_value(ctx, key, state)?,
            clone_value(ctx, value, state)?,
        ))?;
    }

    Ok(target.into_value())
}

fn clone_string_properties<'js>(
    ctx: &Ctx<'js>,
    source: &Object<'js>,
    target: &Object<'js>,
    state: &mut CloneState<'js>,
) -> Result<()> {
    for key in source.keys::<String>() {
        let key = key?;
        let property_value: Value<'js> = source.get(key.as_str())?;
        target.set(key, clone_value(ctx, property_value, state)?)?;
    }
    Ok(())
}

fn seen_value<'js>(value: &Value<'js>, state: &CloneState<'js>) -> Option<Value<'js>> {
    state.seen.get(value).cloned()
}

fn is_dom_exception<'js>(ctx: &Ctx<'js>, object: &Object<'js>) -> Result<bool> {
    let Ok(dom_exception) = ctx.globals().get::<_, Value>("DOMException") else {
        return Ok(false);
    };
    Ok(object.is_instance_of(&dom_exception))
}

fn prepare_transfer<'js>(
    ctx: &Ctx<'js>,
    options: Option<&Value<'js>>,
) -> Result<Vec<(ArrayBuffer<'js>, ArrayBuffer<'js>)>> {
    let Some(options) = options else {
        return Ok(Vec::new());
    };
    if options.is_undefined() || options.is_null() {
        return Ok(Vec::new());
    }

    let Some(object) = options.as_object() else {
        return Err(Exception::throw_type(
            ctx,
            "structuredClone options must be an object",
        ));
    };

    let transfer: Value = object.get("transfer")?;
    if transfer.is_undefined() {
        return Ok(Vec::new());
    }
    let items: Array = CloneIntrinsics::get(ctx)?.collect.call((transfer,))?;
    let mut seen = HashSet::new();
    let mut sources = Vec::new();
    for item in items.iter::<Value<'js>>() {
        let item = item?;
        if !seen.insert(item.clone()) {
            return throw_dom_exception(
                ctx,
                dom_exception_name::DATA_CLONE,
                "Duplicate transferable",
            );
        }
        let Some(buffer) = as_array_buffer(ctx, &item)? else {
            return throw_dom_exception(
                ctx,
                dom_exception_name::DATA_CLONE,
                "Value is not transferable",
            );
        };
        sources.push(buffer);
    }
    sources
        .into_iter()
        .map(|source| {
            let target = copy_array_buffer(ctx, &source)?;
            Ok((source, target))
        })
        .collect()
}

fn as_array_buffer<'js>(ctx: &Ctx<'js>, value: &Value<'js>) -> Result<Option<ArrayBuffer<'js>>> {
    let info: Array = CloneIntrinsics::get(ctx)?
        .buffer_info
        .call((value.clone(),))?;
    if !info.get::<bool>(0)? {
        return Ok(None);
    }
    if info.get::<bool>(1)? {
        return throw_dom_exception(
            ctx,
            dom_exception_name::DATA_CLONE,
            "ArrayBuffer is detached",
        );
    }
    Ok(ArrayBuffer::from_value(value.clone()))
}

fn copy_array_buffer<'js>(ctx: &Ctx<'js>, source: &ArrayBuffer<'js>) -> Result<ArrayBuffer<'js>> {
    let info: Array = CloneIntrinsics::get(ctx)?
        .buffer_info
        .call((source.clone(),))?;
    if info.get::<bool>(1)? {
        return throw_dom_exception(
            ctx,
            dom_exception_name::DATA_CLONE,
            "ArrayBuffer is detached",
        );
    }
    let resizable: bool = info.get(2)?;
    let maximum: usize = info.get(3)?;
    // Copy into Rust-owned memory before running any JavaScript.
    let bytes = unsafe { source.as_bytes() }
        .ok_or_else(|| Exception::throw_type(ctx, "Cannot clone a detached ArrayBuffer"))?
        .to_vec();
    let target: ArrayBuffer =
        CloneIntrinsics::get(ctx)?
            .make_buffer
            .call((bytes.len(), resizable, maximum))?;
    if !bytes.is_empty() {
        let raw = target.as_raw().expect("new buffer is attached");
        // The target is new and no JavaScript runs until after this copy.
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), raw.cast::<u8>().as_ptr(), bytes.len())
        };
    }
    Ok(target)
}

fn finish_transfer<'js>(
    ctx: &Ctx<'js>,
    transfers: Vec<(ArrayBuffer<'js>, ArrayBuffer<'js>)>,
) -> Result<()> {
    // Validate every source before detaching any of them. Getters invoked while
    // cloning may have detached a buffer or changed its bytes or length.
    for (source, _) in &transfers {
        as_array_buffer(ctx, source.as_value())?;
    }
    for (source, target) in &transfers {
        let bytes = unsafe { source.as_bytes() }
            .ok_or_else(|| Exception::throw_type(ctx, "Cannot transfer a detached ArrayBuffer"))?
            .to_vec();
        if target.len() != bytes.len() {
            CloneIntrinsics::get(ctx)?
                .resize_buffer
                .call::<_, ()>((target.clone(), bytes.len()))?;
        }
        if !bytes.is_empty() {
            let raw = target.as_raw().expect("transfer target is attached");
            // The target is not observable until cloning returns.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    bytes.as_ptr(),
                    raw.cast::<u8>().as_ptr(),
                    bytes.len(),
                )
            };
        }
    }
    for (mut source, _) in transfers {
        source.detach();
    }
    Ok(())
}
