use std::env;
use std::fmt::Write as _; // write! sobre String; el alias evita chocar con io::Write
use std::fs::File;
use std::io::{self, BufReader, Read, Write};
use std::process::ExitCode;

const BYTES_POR_LINEA: usize = 16;

/// Convierte un bloque de bytes en una línea completa del hexdump.
fn formatear_linea(offset: usize, chunk: &[u8]) -> String {
    let mut hex = String::with_capacity(49);
    for (j, &b) in chunk.iter().enumerate() {
        if j == 8 {
            hex.push(' ');
        }
        write!(hex, "{b:02x} ").expect("escribir en un String no falla");
    }

    let ascii: String = chunk
        .iter()
        .map(|&b| {
            if (0x20..=0x7e).contains(&b) {
                b as char
            } else {
                '.'
            }
        })
        .collect();

    format!("{offset:08x}  {hex:<49} |{ascii}|")
}

/// Llena `buffer` hasta completarlo o hasta llegar al final de la entrada.
/// Devuelve (bytes_leidos, llegó_al_final).
fn leer_bloque<R: Read>(entrada: &mut R, buffer: &mut [u8]) -> io::Result<(usize, bool)> {
    let mut llenos = 0;
    while llenos < buffer.len() {
        match entrada.read(&mut buffer[llenos..]) {
            Ok(0) => return Ok((llenos, true)),
            Ok(n) => llenos += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok((llenos, false))
}

/// Vuelca cualquier entrada a cualquier salida: no sabe de archivos ni de pantalla.
/// `limite` se implementa con `take`: al agotarse, `read` devuelve 0 como en un EOF.
fn volcar<R: Read, W: Write>(entrada: R, salida: &mut W, limite: Option<u64>) -> io::Result<()> {
    let mut entrada = entrada.take(limite.unwrap_or(u64::MAX));
    let mut buffer = [0u8; BYTES_POR_LINEA];
    let mut total = 0usize;

    loop {
        let (leidos, fin) = leer_bloque(&mut entrada, &mut buffer)?;
        if leidos == 0 {
            break;
        }
        writeln!(salida, "{}", formatear_linea(total, &buffer[..leidos]))?;
        total += leidos;
        if fin {
            break;
        }
    }

    if total > 0 {
        writeln!(salida, "{total:08x}")?;
    }
    salida.flush()?;
    Ok(())
}

fn es_tuberia_rota(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::BrokenPipe
}

/// Prepara un destino (cabecera, apertura, volcado) usando `?` en todo.
fn procesar_ruta<W: Write>(
    path: &str,
    salida: &mut W,
    varias: bool,
    limite: Option<u64>,
) -> io::Result<()> {
    if varias {
        writeln!(salida, "==> {path} <==")?;
    }

    if path == "-" {
        volcar(io::stdin().lock(), salida, limite)
    } else {
        volcar(BufReader::new(File::open(path)?), salida, limite)
    }
}

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    let mut limite: Option<u64> = None;
    let mut rutas: Vec<String> = Vec::new();

    while let Some(arg) = args.next() {
        if arg == "-n" {
            let Some(valor) = args.next() else {
                eprintln!("-n necesita un número de bytes");
                return ExitCode::FAILURE;
            };
            match valor.parse::<u64>() {
                Ok(n) => limite = Some(n),
                Err(e) => {
                    eprintln!("-n espera un número, recibió '{valor}': {e}");
                    return ExitCode::FAILURE;
                }
            }
        } else {
            rutas.push(arg);
        }
    }

    let varias = rutas.len() > 1;
    if rutas.is_empty() {
        rutas.push("-".to_string()); // sin argumentos, leemos stdin
    }

    let stdout = io::stdout();
    let mut salida = stdout.lock();
    let mut hubo_error = false;

    for path in &rutas {
        match procesar_ruta(path, &mut salida, varias, limite) {
            Ok(()) => {}
            Err(e) if es_tuberia_rota(&e) => return ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("No puedo procesar '{path}': {e}");
                hubo_error = true; // seguimos con los demás archivos
            }
        }
    }

    if hubo_error {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

#[cfg(test)]
mod tests {
    use super::{formatear_linea, volcar};
    use std::io::{self, Read, Write};

    /// Simula un Read que devuelve como máximo 1 byte por llamada.
    struct LecturaLenta<'a> {
        datos: &'a [u8],
    }

    impl Read for LecturaLenta<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = buf.len().min(self.datos.len()).min(1);
            buf[..n].copy_from_slice(&self.datos[..n]);
            self.datos = &self.datos[n..];
            Ok(n)
        }
    }

    /// Simula un pipe cerrado: write! debe devolver Err, no hacer panic.
    struct TuberiaRota;

    impl Write for TuberiaRota {
        fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
            Err(io::Error::new(io::ErrorKind::BrokenPipe, "tubería rota"))
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn linea_hello_rust() {
        assert_eq!(
            formatear_linea(0, b"Hello Rust!\n"),
            "00000000  48 65 6c 6c 6f 20 52 75  73 74 21 0a              |Hello Rust!.|"
        );
    }

    #[test]
    fn linea_completa_con_espacio_central() {
        assert_eq!(
            formatear_linea(0, b"ABCDEFGHIJKLMNOP"),
            "00000000  41 42 43 44 45 46 47 48  49 4a 4b 4c 4d 4e 4f 50  |ABCDEFGHIJKLMNOP|"
        );
    }

    #[test]
    fn linea_corta_alinea_la_barra() {
        assert_eq!(
            formatear_linea(0x20, &[0x36, 0x37, 0x38, 0x39, 0x00, 0x01, 0x7f]),
            "00000020  36 37 38 39 00 01 7f                              |6789...|"
        );
    }

    #[test]
    fn offset_siempre_con_8_digitos() {
        assert!(formatear_linea(0x10, b"QRSTUVWXYZ012345").starts_with("00000010  "));
    }

    #[test]
    fn bordes_ascii() {
        let linea = formatear_linea(0, &[0x1f, 0x20, 0x7e, 0x7f, 0x80, 0xff]);
        assert!(linea.starts_with("00000000  1f 20 7e 7f 80 ff"));
        assert!(linea.ends_with("|. ~...|"));
    }

    #[test]
    fn espacio_central_en_8_y_9_bytes() {
        let ocho = formatear_linea(0, b"ABCDEFGH");
        let nueve = formatear_linea(0, b"ABCDEFGHI");
        assert!(ocho.starts_with("00000000  41 42 43 44 45 46 47 48 "));
        assert!(nueve.starts_with("00000000  41 42 43 44 45 46 47 48  49 "));
    }

    #[test]
    fn chunk_vacio() {
        let linea = formatear_linea(0, &[]);
        assert!(linea.starts_with("00000000  "));
        assert!(linea.ends_with("||"));
        assert_eq!(linea.len(), 8 + 2 + 49 + 1 + 2);
    }

    #[test]
    fn volcado_de_memoria_a_memoria() {
        let mut salida = Vec::new();
        volcar(&b"Hello Rust!\n"[..], &mut salida, None).unwrap();
        assert_eq!(
            String::from_utf8(salida).unwrap(),
            "00000000  48 65 6c 6c 6f 20 52 75  73 74 21 0a              |Hello Rust!.|\n0000000c\n"
        );
    }

    #[test]
    fn entrada_vacia_no_imprime_nada() {
        let mut salida = Vec::new();
        volcar(&[][..], &mut salida, None).unwrap();
        assert!(salida.is_empty());
    }

    #[test]
    fn limite_corta_en_medio_de_linea() {
        let mut salida = Vec::new();
        volcar(&b"Hello Rust!\nABCDE"[..], &mut salida, Some(12)).unwrap();
        assert_eq!(
            String::from_utf8(salida).unwrap(),
            "00000000  48 65 6c 6c 6f 20 52 75  73 74 21 0a              |Hello Rust!.|\n0000000c\n"
        );
    }

    #[test]
    fn limite_cero_no_imprime_nada() {
        let mut salida = Vec::new();
        volcar(&b"Hola"[..], &mut salida, Some(0)).unwrap();
        assert!(salida.is_empty());
    }

    #[test]
    fn lectura_parcial_no_genera_lineas_cortas() {
        let datos = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
        let mut normal = Vec::new();
        volcar(&datos[..], &mut normal, None).unwrap();

        let mut lenta = Vec::new();
        volcar(LecturaLenta { datos: &datos[..] }, &mut lenta, None).unwrap();

        assert_eq!(normal, lenta); // salida idéntica aunque lea de 1 en 1
        assert_eq!(lenta.iter().filter(|&&b| b == b'\n').count(), 4); // 3 líneas + total
    }

    #[test]
    fn broken_pipe_es_error_no_panic() {
        let error = volcar(&b"Hola"[..], &mut TuberiaRota, None).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
    }
}
