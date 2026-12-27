capture which require
if _rc ssc install require, replace

capture which reghdfe
if _rc ssc install reghdfe, replace

capture which ftools
if _rc ssc install ftools, replace

capture which gtools
if _rc net install gtools, from("https://github.com/mcaceresb/stata-gtools/raw/master/build/") replace

capture which estout
if _rc ssc install estout, replace

capture which coefplot
if _rc ssc install coefplot, replace
