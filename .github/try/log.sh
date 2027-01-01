bash -e "$1" 2>&1 | tee -a /tmp/log; exit ${PIPESTATUS[0]}
