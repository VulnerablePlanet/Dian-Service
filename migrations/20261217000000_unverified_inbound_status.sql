-- 20261217000000_unverified_inbound_status.sql
-- Un documento recibido cuya firma solo se comprobó por presencia no es un documento aceptado
-- por la DIAN. Se separa el estado para que consumidores y consultas no confundan ambos casos.
ALTER TYPE document_status ADD VALUE IF NOT EXISTS 'received_unverified';
