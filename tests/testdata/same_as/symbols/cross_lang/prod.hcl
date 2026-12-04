resource "aws_security_group" "web" {
  ingress {
    from_port = 8080
    to_port   = 8080
  }
  ingress {
    from_port = 8443
    to_port   = 8443
  }
}
