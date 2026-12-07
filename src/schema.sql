CREATE TABLE IF NOT EXISTS passages(file TEXT NOT NULL,page INTEGER NOT NULL,seq INTEGER NOT NULL,body TEXT NOT NULL,model TEXT NOT NULL,vector TEXT NOT NULL,PRIMARY KEY(file,page,seq));
CREATE TABLE IF NOT EXISTS invoices(id INTEGER PRIMARY KEY,source TEXT NOT NULL,body TEXT NOT NULL,extracted TEXT NOT NULL,reasons TEXT NOT NULL,status TEXT NOT NULL,decision_record TEXT, UNIQUE(source,body));
CREATE TABLE IF NOT EXISTS slots(start TEXT PRIMARY KEY,booked_call TEXT UNIQUE);
CREATE TABLE IF NOT EXISTS calls(sid TEXT PRIMARY KEY,offers TEXT NOT NULL,pending TEXT);
CREATE TABLE IF NOT EXISTS voice_admissions(sid TEXT PRIMARY KEY, caller_key BLOB NOT NULL, started INTEGER NOT NULL, turns INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS voice_admissions_started ON voice_admissions(started);
CREATE TABLE IF NOT EXISTS voice_model_usage(sid TEXT NOT NULL, reserved INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS voice_model_usage_reserved ON voice_model_usage(reserved);
