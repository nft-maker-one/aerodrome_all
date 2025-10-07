    #!/bin/bash
    # database configuration
    DB_NAME="aerodrome1"
    DB_USER="postgres"
    DB_HOST="localhost"
    DB_PORT="5432"
    PSQL=/usr/local/pgsql-17.6/bin/psql

    if ! command -v "$PSQL" &> /dev/null; then 
        echo "Error: psql not found at $PSQL"
        exit 1
    fi

    EXISTS=$("$PSQL" -U "$DB_USER" -h "$DB_HOST" -p "$DB_PORT" -tAc "SELECT 1 FROM pg_database WHERE datname = '$DB_NAME'")

    if [ "$EXISTS" != "1" ]; then 
        "$PSQL" -U "$DB_USER" -h "$DB_HOST" -p "$DB_PORT" -c "CREATE DATABASE \"$DB_NAME\" WITH ENCODING 'UTF8' LC_COLLATE 'en_US.utf8' LC_CTYPE 'en_US.utf8' TEMPLATE template0;"
        if [ $? -eq 0 ]; then
            echo "Database $DB_NAME created successfully."
        else
            echo "Failed to create database $DB_NAME."
            exit 1
        fi 
    else 
        echo "Database $DB_NAME already exists, skipping creation."
    fi

