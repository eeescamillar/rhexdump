use clap::Parser;
use std::fmt::Write as _; // write! sobre String; el alias evita chocar con io::Write
use std::fs::File;
use std::io::{self, BufReader, Read, Write};
use std::process::ExitCode;

const BYTES_POR_LINEA: usize = 16;

#[derive(Parser, Debug)]
#[command(version, about = "Muestra un archivo en hexadecimal y ASCII")]
struct Args {
    /// Bytes (columnas) por línea
    #[arg(short = 'c', long, default_value_t = BYTES_POR_LINEA)]
    columnas: usize,

    /// Imprime como máximo este número de bytes
    #[arg(short = 'n', long)]
    limite: Option<u64>,

    /// Archivos a mostrar ('-' para stdin; sin archivos, lee stdin)
    #[arg(value_name = "ARCHIVO")]
    rutas: Vec<String>,
}

#[derive(Clone, Copy)]
struct Opciones {
    columnas: usize,
    limite: Option<u64>,
}

/// Convierte un bloque de bytes en una línea completa del hexdump.
/// El ancho y el hueco central se calculan a partir de las columnas.
fn formatear_linea(offset: usize, chunk: &[u8], columnas: usize) -> String {
    let con_hueco = columnas.is_multiple_of(2);
    let ancho_hex = columnas
        .saturating_mul(3)
        .saturating_add(usize::from(con_hueco));
    let mitad = columnas / 2;

    let mut hex = String::with_capacity(ancho_hex);
    for (j, &b) in chunk.iter().enumerate() {
        if con_hueco && j == mitad {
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

    format!("{offset:08x}  {hex:<ancho_hex$} |{ascii}|")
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
fn volcar<R: Read, W: Write>(entrada: R, salida: &mut W, opciones: Opciones) -> io::Result<()> {
    let mut entrada = entrada.take(opciones.limite.unwrap_or(u64::MAX));
    let mut buffer = vec![0u8; opciones.columnas];
    let mut total = 0usize;

    loop {
        let (leidos, fin) = leer_bloque(&mut entrada, &mut buffer)?;
        if leidos == 0 {
            break;
        }
        writeln!(
            salida,
            "{}",
            formatear_linea(total, &buffer[..leidos], opciones.columnas)
        )?;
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
    opciones: Opciones,
) -> io::Result<()> {
    if varias {
        writeln!(salida, "==> {path} <==")?;
    }

    if path == "-" {
        volcar(io::stdin().lock(), salida, opciones)
    } else {
        volcar(BufReader::new(File::open(path)?), salida, opciones)
    }
}

fn main() -> ExitCode {
    let args = Args::parse();

    if args.columnas == 0 {
        eprintln!("-c debe ser al menos 1");
        return ExitCode::FAILURE;
    }

    let opciones = Opciones {
        columnas: args.columnas,
        limite: args.limite,
    };
    let varias = args.rutas.len() > 1;
    let rutas = if args.rutas.is_empty() {
        vec!["-".to_string()] // sin archivos, leemos stdin
    } else {
        args.rutas
    };

    let stdout = io::stdout();
    let mut salida = stdout.lock();
    let mut hubo_error = false;

    for path in &rutas {
        match procesar_ruta(path, &mut salida, varias, opciones) {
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
    use super::{Opciones, formatear_linea, volcar};
    use std::io::{self, Read, Write};

    fn opciones() -> Opciones {
        Opciones {
            columnas: 16,
            limite: None,
        }
    }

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
            formatear_linea(0, b"Hello Rust!\n", 16),
            "00000000  48 65 6c 6c 6f 20 52 75  73 74 21 0a              |Hello Rust!.|"
        );
    }

    #[test]
    fn linea_completa_con_espacio_central() {
        assert_eq!(
            formatear_linea(0, b"ABCDEFGHIJKLMNOP", 16),
            "00000000  41 42 43 44 45 46 47 48  49 4a 4b 4c 4d 4e 4f 50  |ABCDEFGHIJKLMNOP|"
        );
    }

    #[test]
    fn linea_corta_alinea_la_barra() {
        assert_eq!(
            formatear_linea(0x20, &[0x36, 0x37, 0x38, 0x39, 0x00, 0x01, 0x7f], 16),
            "00000020  36 37 38 39 00 01 7f                              |6789...|"
        );
    }

    #[test]
    fn offset_siempre_con_8_digitos() {
        assert!(formatear_linea(0x10, b"QRSTUVWXYZ012345", 16).starts_with("00000010  "));
    }

    #[test]
    fn bordes_ascii() {
        let linea = formatear_linea(0, &[0x1f, 0x20, 0x7e, 0x7f, 0x80, 0xff], 16);
        assert!(linea.starts_with("00000000  1f 20 7e 7f 80 ff"));
        assert!(linea.ends_with("|. ~...|"));
    }

    #[test]
    fn espacio_central_en_8_y_9_bytes() {
        let ocho = formatear_linea(0, b"ABCDEFGH", 16);
        let nueve = formatear_linea(0, b"ABCDEFGHI", 16);
        assert!(ocho.starts_with("00000000  41 42 43 44 45 46 47 48 "));
        assert!(nueve.starts_with("00000000  41 42 43 44 45 46 47 48  49 "));
    }

    #[test]
    fn chunk_vacio() {
        let linea = formatear_linea(0, &[], 16);
        assert!(linea.starts_with("00000000  "));
        assert!(linea.ends_with("||"));
        assert_eq!(linea.len(), 8 + 2 + 49 + 1 + 2);
    }

    #[test]
    fn columnas_8_con_hueco_central() {
        assert_eq!(
            formatear_linea(0, b"ABCDEFGH", 8),
            "00000000  41 42 43 44  45 46 47 48  |ABCDEFGH|"
        );
    }

    #[test]
    fn columnas_impares_sin_hueco() {
        assert_eq!(formatear_linea(0, b"abc", 3), "00000000  61 62 63  |abc|");
    }

    #[test]
    fn volcado_de_memoria_a_memoria() {
        let mut salida = Vec::new();
        volcar(&b"Hello Rust!\n"[..], &mut salida, opciones()).unwrap();
        assert_eq!(
            String::from_utf8(salida).unwrap(),
            "00000000  48 65 6c 6c 6f 20 52 75  73 74 21 0a              |Hello Rust!.|\n0000000c\n"
        );
    }

    #[test]
    fn volcar_con_8_columnas() {
        let mut salida = Vec::new();
        volcar(
            &b"ABCDEFGHI"[..],
            &mut salida,
            Opciones {
                columnas: 8,
                limite: None,
            },
        )
        .unwrap();
        let texto = String::from_utf8(salida).unwrap();
        assert!(texto.starts_with("00000000  41 42 43 44  45 46 47 48  |ABCDEFGH|\n"));
        assert!(texto.contains("00000008  49"));
        assert!(texto.ends_with("|I|\n00000009\n"));
    }

    #[test]
    fn entrada_vacia_no_imprime_nada() {
        let mut salida = Vec::new();
        volcar(&[][..], &mut salida, opciones()).unwrap();
        assert!(salida.is_empty());
    }

    #[test]
    fn limite_corta_en_medio_de_linea() {
        let mut salida = Vec::new();
        volcar(
            &b"Hello Rust!\nABCDE"[..],
            &mut salida,
            Opciones {
                columnas: 16,
                limite: Some(12),
            },
        )
        .unwrap();
        assert_eq!(
            String::from_utf8(salida).unwrap(),
            "00000000  48 65 6c 6c 6f 20 52 75  73 74 21 0a              |Hello Rust!.|\n0000000c\n"
        );
    }

    #[test]
    fn limite_cero_no_imprime_nada() {
        let mut salida = Vec::new();
        volcar(
            &b"Hola"[..],
            &mut salida,
            Opciones {
                columnas: 16,
                limite: Some(0),
            },
        )
        .unwrap();
        assert!(salida.is_empty());
    }

    #[test]
    fn lectura_parcial_no_genera_lineas_cortas() {
        let datos = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
        let mut normal = Vec::new();
        volcar(&datos[..], &mut normal, opciones()).unwrap();

        let mut lenta = Vec::new();
        volcar(LecturaLenta { datos: &datos[..] }, &mut lenta, opciones()).unwrap();

        assert_eq!(normal, lenta); // salida idéntica aunque lea de 1 en 1
        assert_eq!(lenta.iter().filter(|&&b| b == b'\n').count(), 4); // 3 líneas + total
    }

    #[test]
    fn broken_pipe_es_error_no_panic() {
        let error = volcar(&b"Hola"[..], &mut TuberiaRota, opciones()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
    }
}
