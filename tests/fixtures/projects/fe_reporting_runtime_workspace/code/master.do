cd /Users/example/aej_fe_project
do ../config_setup/00_requirements.do
import delimited ../data/public/analysis_input.csv, clear
do ../analysis/02_tables.do
