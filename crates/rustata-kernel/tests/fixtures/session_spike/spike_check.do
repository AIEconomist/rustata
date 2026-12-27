program define spike_check, eclass
    local depvar price
    local rhs mpg weight
    generate _spike_flag = mpg
    regress `depvar' `rhs'
    predict _spike_xb, xb
    local nobs = e(N)
    capture drop _nonexistent_variable
    local rc_seen = _rc
    ereturn local spike_note "n=`nobs' rc=`rc_seen'"
end

spike_check
