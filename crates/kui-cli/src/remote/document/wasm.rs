//! Optional, child-only interpreter. This ABI exchanges the same bounded
//! tick and display-list bytes as the Lua guest. There are no host imports.
use super::super::{invalid, packet, read_packet};
use super::surface::Source;
use std::io::{Read, Write};
use wasmi::{Config, Engine, Linker, Module, Store, StoreLimitsBuilder};

pub(super) fn run(
    pack: Source,
    mut input: impl Read,
    mut output: impl Write,
    semantic: bool,
    mut reducer: Option<super::reducer::Adapter>,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut config = Config::default();
    config.consume_fuel(true);
    let engine = Engine::new(&config);
    let module = Module::new(&engine, pack.member("guest.wasm", 1 << 20)?)?;
    let limits = StoreLimitsBuilder::new()
        .memories(1)
        .memory_size(if semantic { 8 << 20 } else { 4 << 20 })
        .table_elements(1024)
        .instances(1)
        .build();
    let mut store = Store::new(&engine, limits);
    store.limiter(|limits| limits);
    store.set_fuel(2_000_000)?;
    let instance = Linker::new(&engine).instantiate_and_start(&mut store, &module)?;
    let memory = instance
        .get_memory(&store, "memory")
        .ok_or_else(|| invalid("guest missing memory"))?;
    let abi = instance
        .get_typed_func::<(), i32>(&store, "surface_abi")?
        .call(&mut store, ())?;
    if abi != if semantic { 0x20000 } else { 0x10000 } {
        return Err(invalid("unsupported Wasm surface ABI").into());
    }
    let inbox = instance
        .get_typed_func::<(), u32>(&store, "inbox")?
        .call(&mut store, ())? as usize;
    let outbox = instance
        .get_typed_func::<(), u32>(&store, "outbox")?
        .call(&mut store, ())? as usize;
    let tick = instance.get_typed_func::<u32, u32>(&store, "tick")?;
    while let Ok(bytes) = read_packet(
        &mut input,
        if semantic {
            super::worker::SEMANTIC
        } else {
            4096
        },
    ) {
        store.set_fuel(if semantic { 40_000_000 } else { 2_000_000 })?;
        let bytes = if let Some(r) = &mut reducer {
            r.input(&bytes)?
        } else {
            bytes
        };
        memory.write(&mut store, inbox, &bytes)?;
        let len = tick.call(&mut store, bytes.len() as u32)? as usize;
        if len > 2 << 20 {
            return Err(invalid("oversize response").into());
        }
        let mut frame = vec![0; len];
        memory.read(&store, outbox, &mut frame)?;
        if let Some(r) = &mut reducer {
            frame = r.output(&frame)?;
        }
        output.write_all(&packet(&frame, 2 << 20)?)?;
        output.flush()?;
    }
    Ok(())
}
