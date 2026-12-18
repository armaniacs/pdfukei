//! Non-blocking, timeout-bounded loopback TCP server for E2E tests.

use std::io::ErrorKind;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const DEFAULT_DEADLINE: Duration = Duration::from_secs(10);
const POLL_INTERVAL: Duration = Duration::from_millis(2);
const STREAM_IO_TIMEOUT: Duration = Duration::from_secs(5);

pub struct TestTcpServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl TestTcpServer {
    pub fn spawn(
        max_requests: usize,
        mut on_connection: impl FnMut(TcpStream) + Send + 'static,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind E2E loopback test server");
        listener
            .set_nonblocking(true)
            .expect("set E2E test listener non-blocking");
        let addr = listener.local_addr().expect("read E2E test listener addr");
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);
        let expires_at = Instant::now() + DEFAULT_DEADLINE;

        let handle = std::thread::spawn(move || {
            let mut handled = 0usize;
            while handled < max_requests
                && !stop_flag.load(Ordering::Acquire)
                && Instant::now() < expires_at
            {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(STREAM_IO_TIMEOUT));
                        let _ = stream.set_write_timeout(Some(STREAM_IO_TIMEOUT));
                        on_connection(stream);
                        handled += 1;
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        std::thread::sleep(POLL_INTERVAL);
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            addr,
            stop,
            handle: Some(handle),
        }
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn join(mut self) -> std::thread::Result<()> {
        self.stop.store(true, Ordering::Release);
        match self.handle.take() {
            Some(handle) => handle.join(),
            None => Ok(()),
        }
    }
}

impl Drop for TestTcpServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}
