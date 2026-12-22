use std::{net::*, sync::Arc, thread, time::Duration};
fn main() {
    println!("connexion a 0.0.0.0 : {:?}", { let l = TcpListener::bind("0.0.0.0:0").unwrap(); TcpStream::connect(l.local_addr().unwrap()).map(|_| ()) });
    for wait in [0, 100, 2000] {
        let server = Arc::new(tiny_http::Server::http("0.0.0.0:0").unwrap());
        let port = server.server_addr().to_ip().unwrap().port();
        let s = server.clone();
        let t = thread::spawn(move || for _ in s.incoming_requests() {});
        server.unblock();
        t.join().unwrap();
        drop(server);
        thread::sleep(Duration::from_millis(wait));
        println!("AVANT, {wait} ms apres : {:?}", tiny_http::Server::http(("0.0.0.0", port)).map(|_| "port libre").map_err(|e| e.to_string()));
        let _ = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(200));
        thread::sleep(Duration::from_millis(100));
        println!("  apres une connexion a 127.0.0.1 : {:?}", TcpListener::bind(("0.0.0.0", port)).map(|_| "port libre"));
    }
}
