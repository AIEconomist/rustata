import { boot } from "./boot";
import "./styles/index.css";

const root = document.getElementById("root");
if (!root) throw new Error("missing #root");

boot(root);
