use ../data/restricted/confidential_panel.dta, clear
reghdfe outcome treatment if sample_flag == 1, absorb(firm)
estout, cells(b) keep(treatment)
coefplot, keep(treatment)
