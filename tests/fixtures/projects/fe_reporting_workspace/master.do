cd /Users/example/replication/fe_project
do 00_setup.do
import delimited data/public/analysis_input.csv, clear
do analysis/tables.do
