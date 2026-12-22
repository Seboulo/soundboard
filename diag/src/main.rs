use std::{io::*, net::*, sync::Arc, thread, time::Duration};
fn ask(port: u16) -> String {
    let mut s = match TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(3)) { Ok(s) => s, Err(e) => return format!("pas de connexion {e}") };
    s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let _ = write!(s, "GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n");
    let mut r = String::new();
    match s.read_to_string(&mut r) { Ok(_) => r.lines().last().unwrap_or("vide").to_string(), Err(e) => format!("erreur {e}") }
}
fn start(port: u16, name: &'static str) -> std::result::Result<(Arc<tiny_http::Server>, thread::JoinHandle<()>, u16), String> {
    let server = Arc::new(tiny_http::Server::http(("0.0.0.0", port)).map_err(|e| e.to_string())?);
    let port = server.server_addr().to_ip().unwrap().port();
    let s = server.clone();
    let t = thread::spawn(move || for r in s.incoming_requests() { let _ = r.respond(tiny_http::Response::from_string(name)); });
    Ok((server, t, port))
}
fn main() {
    let l = TcpListener::bind("0.0.0.0:0").unwrap();
    println!("DIAG deux écoutes en même temps : {:?}", TcpListener::bind(l.local_addr().unwrap()).map(|_| "acceptées").map_err(|e| e.to_string()));
    for used in [false, true] {
        let (server, t, port) = start(0, "ancien").unwrap();
        if used { println!("DIAG avant : {}", ask(port)); }
        server.unblock(); t.join().unwrap(); drop(server);
        println!("DIAG serveur arrêté, port encore ouvert ? {}", ask(port));
        let (server, t, port) = start(0, "ancien").unwrap();
        if used { println!("DIAG avant : {}", ask(port)); }
        server.unblock(); t.join().unwrap(); drop(server);
        match start(port, "nouveau") { Ok(_s) => for _ in 0..3 { println!("DIAG relancé : {}", ask(port)); }, Err(e) => println!("DIAG relancé : {e}") }
    }
}
