echo "::$1::$(tail -c 3600 /tmp/log | tr -d '\r' | sed 's/%/%25/g' | sed ':a;N;$!ba;s/\n/%0A/g')"
