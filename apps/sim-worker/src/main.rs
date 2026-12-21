//! Line-oriented process boundary. No simulation is claimed unless a real backend is present.
use simulation_protocol::{WorkerRequest, WorkerResponse};
use std::io::{self, BufRead, Write};
fn emit(out: &mut impl Write, msg: &WorkerResponse) -> io::Result<()> {
    serde_json::to_writer(&mut *out, msg).map_err(io::Error::other)?;
    out.write_all(b"\n")?;
    out.flush()
}
fn main() -> io::Result<()> {
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.len() > 16 * 1024 * 1024 {
            emit(
                &mut stdout,
                &(WorkerResponse::Failed {
                    request_id: None,
                    code: "REQUEST_TOO_LARGE".into(),
                    message: "Worker requests are limited to 16 MiB.".into(),
                }),
            )?;
            continue;
        }
        let request = match serde_json::from_str::<WorkerRequest>(&line) {
            Ok(v) => v,
            Err(e) => {
                emit(
                    &mut stdout,
                    &(WorkerResponse::Failed {
                        request_id: None,
                        code: "INVALID_REQUEST".into(),
                        message: e.to_string(),
                    }),
                )?;
                continue;
            }
        };
        match request {
            WorkerRequest::Ping =>
                emit(
                    &mut stdout,
                    &(WorkerResponse::Ready {
                        version: env!("CARGO_PKG_VERSION").into(),
                        backend_available: false,
                    })
                )?,
            WorkerRequest::Cancel { request_id } =>
                emit(&mut stdout, &(WorkerResponse::Cancelled { request_id }))?,
            WorkerRequest::Run { request_id, .. } =>
                emit(
                    &mut stdout,
                    &(WorkerResponse::Failed {
                        request_id: Some(request_id),
                        code: "NGSPICE_UNAVAILABLE".into(),
                        message: "This build has no bundled ngspice shared-library backend. No results were generated.".into(),
                    })
                )?,
        }
    }
    Ok(())
}
