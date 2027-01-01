//! Windows has no Unix socketpair. Keep bytes in process with a bounded
//! duplex pipe. Closing the pump wakes both blocked halves.
use super::*;
use std::{
    io::Read,
    net::Shutdown,
    ptr::{null, null_mut},
    sync::Mutex,
};
use tokio::io::{DuplexStream, ReadHalf, WriteHalf};
use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};

#[derive(Clone)]
pub struct Socket {
    input: Arc<Mutex<ReadHalf<DuplexStream>>>,
    output: Arc<Mutex<WriteHalf<DuplexStream>>>,
}

pub(super) fn pair() -> io::Result<(Connection, Bridge, Stop)> {
    let (local, bridge) = tokio::io::duplex(64 * 1024);
    let (input, output) = tokio::io::split(local);
    let socket = Socket {
        input: Arc::new(Mutex::new(input)),
        output: Arc::new(Mutex::new(output)),
    };
    let stop = Arc::new(tokio::sync::Notify::new());
    Ok((
        Connection {
            socket,
            stop: stop.clone(),
        },
        bridge,
        stop,
    ))
}
impl Socket {
    pub fn try_clone(&self) -> io::Result<Self> {
        Ok(self.clone())
    }
    pub fn shutdown(&self, _: Shutdown) -> io::Result<()> {
        // The caller has already notified the pump. Do not wait on a writer.
        Ok(())
    }
}
impl Read for Socket {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        pollster::block_on(self.input.lock().unwrap().read(buf))
    }
}
impl Write for Socket {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        pollster::block_on(self.output.lock().unwrap().write(buf))
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

// Use per-user DPAPI. Never fall back to saving a plaintext private key.
pub(super) fn protect(data: &[u8], encrypt: bool) -> io::Result<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: data.len().try_into().map_err(bad)?,
        pbData: data.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: input is read-only and lives through the call. Windows
    // allocates the successful output and transfers ownership to us.
    unsafe {
        let ok = if encrypt {
            CryptProtectData(
                &input,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        if output.pbData.is_null() {
            return Err(bad("empty device key"));
        }
        let result = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        Ok(result)
    }
}
