//! One isolated QuickJS WebAssembly instance per provider request. No WASI
//! context, filesystem, network, module loader or host tool callbacks.
use futures_util::future::BoxFuture;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};
use wasmtime::{
    Caller, Config, Engine, Instance, Linker, Memory, Module, Store, StoreLimits,
    StoreLimitsBuilder, WasmParams, WasmResults,
};

const WASM: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/quickjs.wasm"));
pub(super) const AVAILABLE: bool = !WASM.is_empty();
const FAILURE: &str = "JavaScript execution failed or exceeded its limits";
const OVERSIZE: &str = "Code Mode output too large. Return a smaller summary.";
struct Runtime {
    module: Module,
    linker: Linker<StoreLimits>,
}

impl Runtime {
    fn compile() -> wasmtime::Result<Self> {
        let mut config = Config::new();
        config
            .consume_fuel(true)
            .cranelift_opt_level(wasmtime::OptLevel::None);
        let engine = Engine::new(&config)?;
        let module = Module::new(&engine, WASM)?;
        let mut linker = Linker::new(&engine);
        linker.func_wrap("env", "host_get_timezone_offset", |_: i32, _: i32| 0i32)?;
        linker.func_wrap("env", "host_interrupt", || 0i32)?;
        linker.func_wrap("env", "host_promise_rejection", |_: i32, _: i32, _: i32| {})?;
        for name in ["host_module_normalize", "host_module_load"] {
            linker.func_wrap("env", name, |_: i32, _: i32| 0i32)?;
        }
        // QuickJS initializes its performance clock when creating a context.
        linker.func_wrap(
            "wasi_snapshot_preview1",
            "clock_time_get",
            |mut caller: Caller<'_, StoreLimits>, _: i32, _: i64, ptr: u32| {
                let Some(memory) = caller.get_export("memory").and_then(|e| e.into_memory()) else {
                    return 21i32;
                };
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64;
                if memory
                    .write(&mut caller, ptr as usize, &(now * 1_000_000).to_le_bytes())
                    .is_ok()
                {
                    0
                } else {
                    21
                }
            },
        )?;
        linker.func_wrap("wasi_snapshot_preview1", "random_get", |_: i32, _: i32| {
            52i32
        })?;
        linker.define_unknown_imports_as_traps(&module)?;
        Ok(Self { module, linker })
    }
}

pub(super) struct Guest {
    store: Store<StoreLimits>,
    instance: Instance,
    memory: Memory,
}

impl Guest {
    pub async fn runtime() -> Result<(), &'static str> {
        Self::compiled().await.map(|_| ())
    }
    async fn compiled() -> Result<&'static Runtime, &'static str> {
        // A cancelled first request may drop its waiter. Keep compilation
        // inside the process-wide lock so it cannot start another compiler.
        static MODULE: OnceLock<Result<Runtime, &'static str>> = OnceLock::new();
        let compiled = match MODULE.get() {
            Some(ready) => ready,
            None => tokio::task::spawn_blocking(|| {
                MODULE.get_or_init(|| Runtime::compile().map_err(|_| "Could not compile QuickJS"))
            })
            .await
            .map_err(|_| FAILURE)?,
        };
        compiled.as_ref().map_err(|e| *e)
    }
    pub fn new() -> BoxFuture<'static, Result<Self, &'static str>> {
        Box::pin(Self::instantiate())
    }
    async fn instantiate() -> Result<Self, &'static str> {
        let runtime = Self::compiled().await?;
        let limits = StoreLimitsBuilder::new()
            .memory_size(32 * 1024 * 1024)
            .instances(1)
            .memories(1)
            .build();
        let mut store = Store::new(runtime.module.engine(), limits);
        store.limiter(|limits| limits);
        store.set_fuel(2_000_000_000).map_err(|_| FAILURE)?;
        store
            .fuel_async_yield_interval(Some(100_000))
            .map_err(|_| FAILURE)?;
        let instance = runtime
            .linker
            .instantiate_async(&mut store, &runtime.module)
            .await
            .map_err(|_| FAILURE)?;
        let memory = instance.get_memory(&mut store, "memory").ok_or(FAILURE)?;
        let mut vm = Self {
            store,
            instance,
            memory,
        };
        vm.call::<_, ()>("_initialize", ()).await?;
        if vm.call::<_, i32>("qjs_init", ()).await? != 0 {
            return Err(FAILURE);
        }
        vm.call::<_, ()>("qjs_set_memory_limit", 16 * 1024 * 1024)
            .await?;
        Ok(vm)
    }
    async fn call<P: WasmParams + Send + Sync, R: WasmResults + Send + Sync>(
        &mut self,
        name: &str,
        args: P,
    ) -> Result<R, &'static str> {
        self.instance
            .get_typed_func::<P, R>(&mut self.store, name)
            .map_err(|_| FAILURE)?
            .call_async(&mut self.store, args)
            .await
            .map_err(|_| FAILURE)
    }
    async fn eval(&mut self, code: &str) -> Result<u32, &'static str> {
        let len = u32::try_from(code.len()).map_err(|_| FAILURE)?;
        let ptr: u32 = self.call("wasm_malloc", len + 1).await?;
        if ptr == 0 {
            return Err(FAILURE);
        }
        self.memory
            .write(&mut self.store, ptr as usize, code.as_bytes())
            .map_err(|_| FAILURE)?;
        self.memory
            .write(&mut self.store, (ptr + len) as usize, &[0])
            .map_err(|_| FAILURE)?;
        let value: u32 = self.call("qjs_eval", (ptr, len, ptr + len, 0)).await?;
        self.call::<_, ()>("wasm_free", ptr).await?;
        if value == 0 || self.call::<_, i32>("qjs_is_exception", value).await? != 0 {
            return Err(FAILURE);
        }
        Ok(value)
    }
    pub fn advance<'a>(&'a mut self, code: &'a str) -> BoxFuture<'a, Result<String, &'static str>> {
        Box::pin(self.advance_inner(code))
    }
    async fn advance_inner(&mut self, code: &str) -> Result<String, &'static str> {
        let result = self.eval(code).await?;
        self.call::<_, ()>("qjs_free_value", result).await?;
        while self.call::<_, i32>("qjs_is_job_pending", ()).await? != 0 {
            if self.call::<_, i32>("qjs_execute_pending_job", ()).await? < 0 {
                return Err(FAILURE);
            }
        }
        let value = self.eval("__next()").await?;
        let ptr: u32 = self.call("qjs_get_string", value).await?;
        if ptr == 0 {
            return Err(FAILURE);
        }
        let bytes = self
            .memory
            .data(&self.store)
            .get(ptr as usize..)
            .ok_or(FAILURE)?;
        let end = bytes
            .iter()
            .take(3 * 65536 + 1)
            .position(|b| *b == 0)
            .ok_or(OVERSIZE)?;
        let text = std::str::from_utf8(&bytes[..end])
            .map_err(|_| FAILURE)?
            .to_owned();
        if text.encode_utf16().count() > 65536 {
            return Err(OVERSIZE);
        }
        self.call::<_, ()>("qjs_free_cstring", ptr).await?;
        self.call::<_, ()>("qjs_free_value", value).await?;
        Ok(text)
    }
}
