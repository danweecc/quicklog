//! Create an empty Log4OM 2 database on a MySQL/MariaDB server that has none yet.
//!
//! The tables are the ones Log4OM 2 itself creates (`informations` with dbversion 3, and
//! `log`), so Log4OM and other clients can use the database too. Nothing is ever dropped:
//! if the database already has a `log` table it is left exactly as it is.

use super::*;

/// What `create_database` did.
#[derive(Debug, Clone, PartialEq)]
pub enum CreateOutcome {
    /// The database and its tables were created (or completed) and are empty.
    Created,
    /// A Log4OM `log` table was already there, with this many QSOs: nothing was changed.
    AlreadyThere(u64),
}

/// Log4OM 2's `informations` table (program name and database version).
const INFORMATIONS: &str = "CREATE TABLE IF NOT EXISTS `informations` (
  `programname` VARCHAR(50) NOT NULL,
  `programversion` VARCHAR(50) NOT NULL DEFAULT '',
  `dbversion` INTEGER NOT NULL DEFAULT 0
) ENGINE = InnoDB DEFAULT CHARACTER SET = utf8mb4";

/// Log4OM 2's `log` table, column for column. The extra index on `callsign` is QuickLog's:
/// it keeps the duplicate check fast and Log4OM doesn't mind it.
const LOG: &str = "CREATE TABLE IF NOT EXISTS `log` (
  `qsoid` BIGINT(17) NOT NULL,
  `callsign` VARCHAR(50) NOT NULL,
  `band` VARCHAR(10) NOT NULL,
  `mode` VARCHAR(30) NOT NULL,
  `qsodate` DATETIME NOT NULL,
  `address` VARCHAR(500) DEFAULT '',
  `arrlsect` VARCHAR(50) DEFAULT '',
  `age` DECIMAL(18, 3),
  `aindex` DECIMAL(18, 3),
  `antaz` DECIMAL(18, 3),
  `antel` DECIMAL(18, 3),
  `antpath` VARCHAR(50) DEFAULT '',
  `antenna` VARCHAR(100) DEFAULT '',
  `arrlcheck` VARCHAR(50) DEFAULT '',
  `bandrx` VARCHAR(10) DEFAULT '',
  `callsignurl` VARCHAR(300) DEFAULT '',
  `class` VARCHAR(50) DEFAULT '',
  `cnty` VARCHAR(200) DEFAULT '',
  `comment` VARCHAR(500) DEFAULT '',
  `cont` VARCHAR(2) DEFAULT '',
  `contactassociations` VARCHAR(500) DEFAULT '',
  `contactedop` VARCHAR(50) DEFAULT '',
  `contactreferences` JSON,
  `contestid` VARCHAR(50) DEFAULT '',
  `country` VARCHAR(100) DEFAULT '',
  `cqzone` INTEGER,
  `distance` DECIMAL(18, 3),
  `dxcc` INTEGER NOT NULL DEFAULT 0,
  `eqcall` VARCHAR(50),
  `email` VARCHAR(100) DEFAULT '',
  `forceinit` INTEGER DEFAULT 0,
  `freq` DECIMAL(18, 3) NOT NULL DEFAULT 0,
  `freqrx` DECIMAL(18, 3) NOT NULL DEFAULT 0,
  `gridsquare` VARCHAR(10) DEFAULT '',
  `ituzone` INTEGER,
  `kindex` DECIMAL(18, 3),
  `lat` DECIMAL(18, 10),
  `lon` DECIMAL(18, 10),
  `maxbursts` DECIMAL(18, 3),
  `msshower` VARCHAR(50) DEFAULT '',
  `myassociations` VARCHAR(500) DEFAULT '',
  `mydxcc` INTEGER,
  `mylat` DECIMAL(18, 10),
  `mylon` DECIMAL(18, 10),
  `mycity` VARCHAR(100) DEFAULT '',
  `mycnty` VARCHAR(200) DEFAULT '',
  `mycountry` VARCHAR(100) DEFAULT '',
  `mycqzone` INTEGER,
  `mygridsquare` VARCHAR(10) DEFAULT '',
  `myituZone` INTEGER,
  `myname` VARCHAR(300) DEFAULT '',
  `mypostalcode` VARCHAR(50) DEFAULT '',
  `myreferences` JSON,
  `myrig` VARCHAR(300) DEFAULT '',
  `mysig` VARCHAR(300) DEFAULT '',
  `mysiginfo` VARCHAR(300) DEFAULT '',
  `mystate` VARCHAR(200) DEFAULT '',
  `mystreet` VARCHAR(200) DEFAULT '',
  `mufday` DECIMAL(18, 3) DEFAULT 0,
  `name` VARCHAR(300) DEFAULT '',
  `notes` VARCHAR(2000) DEFAULT '',
  `nrbursts` DECIMAL(18, 3),
  `nrpings` DECIMAL(18, 3),
  `operator` VARCHAR(50) DEFAULT '',
  `ownercallsign` VARCHAR(50) DEFAULT '',
  `pfx` VARCHAR(50) DEFAULT '',
  `precedence` VARCHAR(50) DEFAULT '',
  `programid` VARCHAR(50) DEFAULT '',
  `programversion` VARCHAR(50) DEFAULT '',
  `propmode` VARCHAR(50) DEFAULT '',
  `qslmsg` VARCHAR(300) DEFAULT '',
  `qslvia` VARCHAR(300) DEFAULT '',
  `qsocomplete` VARCHAR(50) DEFAULT '',
  `qsoconfirmations` JSON,
  `qsoenddate` DATETIME DEFAULT NULL,
  `qsorandom` INTEGER NOT NULL DEFAULT 1,
  `qth` VARCHAR(300) DEFAULT '',
  `region` VARCHAR(50) DEFAULT '',
  `reliability` DECIMAL(18, 3) DEFAULT 0,
  `rstrcvd` VARCHAR(10) DEFAULT '',
  `rstsent` VARCHAR(10) DEFAULT '',
  `rxpwr` DECIMAL(18, 3),
  `satelliteqso` INTEGER DEFAULT 0,
  `satmode` VARCHAR(50) DEFAULT '',
  `satname` VARCHAR(300) DEFAULT '',
  `sfi` DECIMAL(18, 3),
  `sig` VARCHAR(300) DEFAULT '',
  `siginfo` VARCHAR(300) DEFAULT '',
  `signaltonoiseratio` DECIMAL(18, 3) DEFAULT 0,
  `stationcallsign` VARCHAR(50) NOT NULL,
  `srx` DECIMAL(18, 3),
  `srxstring` VARCHAR(50) DEFAULT '',
  `state` VARCHAR(200) DEFAULT '',
  `stx` DECIMAL(18, 3),
  `stxstring` VARCHAR(50) DEFAULT '',
  `swl` INTEGER DEFAULT 0,
  `sunspots` INTEGER DEFAULT 0,
  `txpwr` DECIMAL(18, 3),
  PRIMARY KEY (`mode`, `qsodate`, `band`, `callsign`),
  UNIQUE KEY `QsoId_UNIQUE` (`qsoid`),
  KEY `quicklog_callsign` (`callsign`)
) ENGINE = InnoDB DEFAULT CHARACTER SET = utf8mb4";

/// A database name we are willing to put in a statement: letters, digits, `_` and `$`.
fn valid_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 64 && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

impl Source {
    /// Connect to the server without choosing a database (it may not exist yet).
    fn connect_server(&self) -> Result<mysql::Conn> {
        let opts = mysql::OptsBuilder::new()
            .ip_or_hostname(Some(self.host.clone()))
            .tcp_port(self.port)
            .user(Some(self.user.clone()))
            .pass(Some(self.password.clone()))
            .tcp_connect_timeout(Some(std::time::Duration::from_secs(5)))
            .read_timeout(Some(std::time::Duration::from_secs(60)));
        let mut conn = mysql::Conn::new(opts).with_context(|| format!("connecting to {}:{}", self.host, self.port))?;
        conn.query_drop("SET NAMES utf8mb4")?;
        Ok(conn)
    }

    /// Create this database with Log4OM 2's tables if it has no `log` table yet.
    /// Never drops or changes anything that is already there. The user needs the CREATE
    /// privilege on the server (or the database must already exist, empty).
    pub fn create_database(&self) -> Result<CreateOutcome> {
        let name = self.database.trim();
        if !valid_name(name) {
            return Err(anyhow!("database name '{name}' should be letters, digits and _ only"));
        }
        let mut conn = self.connect_server()?;
        let exists: Option<String> = conn.exec_first("SELECT schema_name FROM information_schema.schemata WHERE schema_name = ?", (name,))?;
        if exists.is_none() {
            conn.query_drop(format!("CREATE DATABASE IF NOT EXISTS `{name}` DEFAULT CHARACTER SET utf8mb4"))
                .with_context(|| format!("creating database {name} (does this user have the CREATE privilege?)"))?;
        }
        conn.query_drop(format!("USE `{name}`"))?;
        let has_log: Option<String> =
            conn.exec_first("SELECT table_name FROM information_schema.tables WHERE table_schema = ? AND table_name = 'log'", (name,))?;
        if has_log.is_some() {
            let n: u64 = conn.query_first("SELECT COUNT(*) FROM log")?.unwrap_or(0);
            return Ok(CreateOutcome::AlreadyThere(n));
        }
        conn.query_drop(INFORMATIONS)?;
        let rows: u64 = conn.query_first("SELECT COUNT(*) FROM informations")?.unwrap_or(0);
        if rows == 0 {
            conn.query_drop("INSERT INTO informations (programname, programversion, dbversion) VALUES ('LOG4OM2', '', 3)")?;
        }
        conn.query_drop(LOG)?;
        Ok(CreateOutcome::Created)
    }
}

/// Which server and database a connection really reaches, however it was addressed
/// (an IP address and a DNS name for the same server give the same answer).
pub fn server_identity(conn: &mut mysql::Conn) -> Result<String> {
    let v: Option<String> = conn.query_first("SELECT CONCAT(@@hostname, ':', @@port, '/', DATABASE())")?;
    v.ok_or_else(|| anyhow!("server did not say who it is"))
}

/// True when the `log` table has no QSOs at all (a new database).
pub fn log_is_empty(conn: &mut mysql::Conn) -> Result<bool> {
    let any: Option<i64> = conn.query_first("SELECT 1 FROM log LIMIT 1")?;
    Ok(any.is_none())
}

#[cfg(test)]
mod tests {
    use super::valid_name;

    #[test]
    fn names() {
        assert!(valid_name("log4om2"));
        assert!(valid_name("my_log"));
        assert!(!valid_name(""));
        assert!(!valid_name("a`; DROP TABLE log; --"));
        assert!(!valid_name("my log"));
    }
}
