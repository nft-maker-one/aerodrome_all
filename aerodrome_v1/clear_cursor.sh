#//bin/bash
export DATABASE_URL="postgres://postgres:lwj338820@localhost:5432/aerodrome1?sslmode=disable"
PSQL_PATH="/usr/local/pgsql-17.6/bin/psql"

show_cursor_status() {
    $PSQL_PATH "$DATABASE_URL" -c "
        SELECT *
        FROM cursors
        ORDER BY block_num DESC;
    " 2> /dev/null

    echo ""
}

clear_all_cursors() {
    local count=$($PSQL_PATH "$DATABASE_URL" -t -c "SELECT count(*) FROM cursors;")
    $PSQL_PATH "$DATABASE_URL" -c "DELETE FROM cursors;" 2>/dev/null
    echo -e "delete $count rows of cursor records;"
    echo ""
}

case "${1:-help}" in
    "status")
        show_cursor_status
        ;;
    "clear")
        clear_all_cursors
        ;;
    "help"|*)
        echo "use status to check for cursor status, use clear to clear the historical cursor"
        ;;
esac



